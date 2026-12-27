use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use quire_core::archive::export_project_archive;
use quire_core::impose::ImpositionSpec;
use quire_core::model::{AssetStore, LiteraryNode, NodeId, NodeKind, Project, Work};
use quire_core::typeset::FontRegistry;

use crate::files::FileStore;
use crate::host::HostServices;

use super::parser::{percent_decode, prefers_json_over_html};
use super::router::{handle_connection, with_session};
use super::session_table::{
    CreateSessionError, HttpAppState, IDLE_LOADED_EVICT_AFTER, MAX_CONNS, MAX_SESSIONS,
    SharedSession,
};
use super::{
    HttpServerOptions, ServerEndpoints, dispatch_accepted_connection, format_loopback_base_url,
    run_http_server, validate_loopback_bind_host,
};

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_host(tag: &str) -> (PathBuf, Arc<HostServices>) {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("quire-http-{tag}-{}-{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let host = Arc::new(HostServices::with_data_root_and_fonts(
        root.clone(),
        Arc::new(FontRegistry::new()),
    ));
    (root, host)
}

fn test_endpoints() -> ServerEndpoints {
    ServerEndpoints {
        bind_addr: "127.0.0.1:7420".into(),
        port: 7420,
        local_mcp_url: "http://127.0.0.1:7420/mcp".into(),
    }
}

fn send_raw_http(state: &Arc<HttpAppState>, raw_req: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client.write_all(raw_req.as_bytes()).unwrap();
    client.flush().unwrap();
    let _ = client.shutdown(std::net::Shutdown::Write);
    let mut resp = String::new();
    client.read_to_string(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
}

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
    let (tmp1, host1) = temp_host("evict-1");
    let (tmp2, host2) = temp_host("evict-2");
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
            local_mcp_url: "http://127.0.0.1:0/mcp".into(),
        },
        false,
        Arc::new(AtomicBool::new(false)),
        host1,
    )
    .unwrap();

    // Fill all 32 slots with EMPTY sessions -> 33rd session evicts oldest empty session (no DoS lockout!).
    let mut empty_ids = Vec::new();
    for _ in 0..MAX_SESSIONS {
        let (sid, _) = state.create_session().expect("empty session");
        assert!(
            sid.strip_prefix("quire-").is_some_and(|hex| hex.len() == 32
                && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))),
            "expected CSPRNG quire-<32 hex> session id, got: {sid}"
        );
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
            local_mcp_url: "http://127.0.0.1:0/mcp".into(),
        },
        false,
        Arc::new(AtomicBool::new(false)),
        host2,
    )
    .unwrap();
    let mut loaded_ids = Vec::new();
    for _ in 0..MAX_SESSIONS {
        let (sid, srv) = state2.create_session().expect("loaded session");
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
    let _ = fs::remove_dir_all(&tmp1);
    let _ = fs::remove_dir_all(&tmp2);
}

#[test]
fn phase2_http_endpoints_serve_assets_theme_css_and_shutdown() {
    let (tmp_root, host) = temp_host("phase2");
    let tmp_theme = host.theme_css().path().to_path_buf();

    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::clone(&shutdown_flag),
            Arc::clone(&host),
        )
        .unwrap(),
    );

    // 1. Missing theme.css -> 200 OK empty text/css stylesheet (GET and HEAD), while /api/info
    //    still reports custom_theme_css_present: false.
    let no_theme = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(no_theme.starts_with("HTTP/1.1 200 OK"), "{no_theme}");
    assert!(no_theme.contains("Content-Type: text/css; charset=utf-8"));
    assert!(no_theme.contains("Cache-Control: no-cache"));
    assert!(no_theme.contains("Content-Length: 0"));
    assert_eq!(no_theme.split("\r\n\r\n").nth(1), Some(""));

    let no_theme_head = send_raw_http(
        &state,
        "HEAD /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        no_theme_head.starts_with("HTTP/1.1 200 OK"),
        "{no_theme_head}"
    );
    assert!(no_theme_head.contains("Content-Type: text/css; charset=utf-8"));
    assert!(no_theme_head.contains("Cache-Control: no-cache"));
    assert!(no_theme_head.contains("Content-Length: 0"));
    assert_eq!(no_theme_head.split("\r\n\r\n").nth(1), Some(""));

    let initial_info = send_raw_http(
        &state,
        "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        initial_info.starts_with("HTTP/1.1 200 OK"),
        "{initial_info}"
    );
    let info_json: serde_json::Value =
        serde_json::from_str(initial_info.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(info_json["name"], "quire");
    assert_eq!(info_json["mode"], "local_native");
    assert_eq!(info_json["can_shutdown"], true);
    assert_eq!(info_json["custom_theme_css_present"], false);
    assert!(info_json["custom_theme_css_path"].is_string());
    assert_eq!(info_json["local_mcp_url"], "http://127.0.0.1:7420/mcp");
    for removed in [
        "lan_enabled",
        "lan_mcp_url",
        "auth_required",
        "can_write_host_library",
        "can_override_compile_limit",
    ] {
        assert!(
            info_json.get(removed).is_none(),
            "/api/info must not expose removed field {removed}: {info_json}"
        );
    }

    // 2. Present theme.css -> 200 OK with text/css body.
    fs::create_dir_all(&tmp_root).unwrap();
    fs::write(&tmp_theme, ":root { --q-accent: #123456; }").unwrap();
    let has_theme = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(has_theme.starts_with("HTTP/1.1 200 OK"));
    assert!(has_theme.contains("Content-Type: text/css; charset=utf-8"));
    assert!(has_theme.contains("--q-accent: #123456"));

    // 2b. Loopback POST / DELETE /api/theme.css update and remove theme.css cleanly.
    let new_css = ":root { --q-accent: #abcdef; }\n";
    let post_theme = send_raw_http(
        &state,
        &format!(
            "POST /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: text/css\r\nContent-Length: {}\r\n\r\n{new_css}",
            new_css.len()
        ),
    );
    assert!(post_theme.starts_with("HTTP/1.1 200 OK"));
    assert!(post_theme.contains("\"custom_theme_css_present\":true"));
    let updated_theme = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(updated_theme.contains("--q-accent: #abcdef"));

    let del_theme = send_raw_http(
        &state,
        "DELETE /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(del_theme.starts_with("HTTP/1.1 200 OK"));
    assert!(del_theme.contains("\"removed\":true"));
    let cleared_theme = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        cleared_theme.starts_with("HTTP/1.1 200 OK"),
        "{cleared_theme}"
    );
    assert!(cleared_theme.contains("Content-Type: text/css; charset=utf-8"));
    assert!(cleared_theme.contains("Cache-Control: no-cache"));
    assert!(cleared_theme.contains("Content-Length: 0"));
    assert_eq!(cleared_theme.split("\r\n\r\n").nth(1), Some(""));

    let cleared_theme_head = send_raw_http(
        &state,
        "HEAD /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        cleared_theme_head.starts_with("HTTP/1.1 200 OK"),
        "{cleared_theme_head}"
    );
    assert!(cleared_theme_head.contains("Content-Type: text/css; charset=utf-8"));
    assert!(cleared_theme_head.contains("Cache-Control: no-cache"));
    assert!(cleared_theme_head.contains("Content-Length: 0"));
    assert_eq!(cleared_theme_head.split("\r\n\r\n").nth(1), Some(""));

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
        assert!(guard.session.has_custom_asset("orn-1"));
    }

    let missing_sid = send_raw_http(
        &state,
        "GET /api/asset?id=fig-1 HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(missing_sid.starts_with("HTTP/1.1 400 Bad Request"));

    let asset_ok = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=fig-1 HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(asset_ok.starts_with("HTTP/1.1 200 OK"));
    assert!(asset_ok.contains("Content-Type: image/svg+xml"));
    assert!(asset_ok.contains("<svg "));
    assert!(!asset_ok.contains("Content-Disposition:"));

    for (id, flags, named) in [
        ("fig-1", "download=1", true),
        ("fig-1", "preview=1&download=1", false),
        ("orn-1", "download=1", false),
        ("orn-1", "category=ornaments", false),
    ] {
        let response = send_raw_http(
            &state,
            &format!(
                "GET /api/asset?id={id}&{flags} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert_eq!(response.contains("Content-Disposition:"), named);
        if named {
            assert!(response.contains(r#"attachment; filename="fig-1.svg""#));
        }
    }

    let custom_ok = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=orn-1 HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(custom_ok.starts_with("HTTP/1.1 200 OK"));

    // 4. Loopback shutdown triggers the shutdown flag cleanly.
    let shut_ok = send_raw_http(
        &state,
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(shut_ok.starts_with("HTTP/1.1 200 OK"));
    assert!(shutdown_flag.load(Ordering::SeqCst));

    // 5. Accept header negotiation helper for GET /.
    assert!(prefers_json_over_html(Some("application/json")));
    assert!(!prefers_json_over_html(Some("text/html,application/json")));
    assert!(!prefers_json_over_html(None));

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_cross_session_asset_sync_serves_and_evicts_via_api_asset() {
    let (tmp_root, host) = temp_host("cross-session-http");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let archive = export_project_archive(&Project::from_work(Work {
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

    let (sid_a, srv_a) = state.create_session().ok().unwrap();
    let (sid_b, srv_b) = state.create_session().ok().unwrap();
    srv_a
        .lock()
        .unwrap()
        .session
        .load_project_archive(&archive)
        .unwrap();
    srv_b
        .lock()
        .unwrap()
        .session
        .load_project_archive(&archive)
        .unwrap();

    // Session A uploads and registers an ornament over HTTP `/api/upload` + `/mcp`.
    let svg =
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><circle r="4"/></svg>"#;
    let upload_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=star.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\nContent-Length: {}\r\n\r\n{svg}",
            svg.len()
        ),
    );
    assert!(upload_resp.starts_with("HTTP/1.1 200 OK"), "{upload_resp}");
    let upload_json: serde_json::Value =
        serde_json::from_str(upload_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let upload_id = upload_json["upload_id"].as_str().unwrap();

    let reg_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "register_local_asset",
            "arguments": {
                "category": "ornaments",
                "asset_id": "star-orn",
                "upload_id": upload_id
            }
        }
    })
    .to_string();
    let reg_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{reg_body}",
            reg_body.len()
        ),
    );
    assert!(reg_resp.starts_with("HTTP/1.1 200 OK"), "{reg_resp}");
    assert!(reg_resp.contains("\"isError\":false"), "{reg_resp}");

    // Session B immediately receives `star-orn` via `GET /api/asset` AND syncs it into its session!
    let b_get = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=star-orn HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\n\r\n"
        ),
    );
    assert!(b_get.starts_with("HTTP/1.1 200 OK"), "{b_get}");
    assert!(b_get.contains("<circle r=\"4\"/>"));
    assert!(srv_b.lock().unwrap().session.has_custom_asset("star-orn"));
    let change = srv_b.lock().unwrap().session.state_version();
    assert!(b_get.contains(&format!("X-Quire-Library-Revision: {change}\r\n")));
    assert!(b_get.contains("X-Quire-Book-Asset-Revision: 0\r\n"));
    // Even if the thumbnail response was lost, an unrelated command reports
    // the same watermark. The writing session has no peer change to announce.
    assert!(!reg_resp.contains("X-Quire-Library-Revision:"));
    let limits = r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"set_session_limits","arguments":{}}}"#;
    let check = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{limits}",
            limits.len()
        ),
    );
    assert!(check.contains(&format!("X-Quire-Library-Revision: {change}\r\n")));
    assert_eq!(srv_b.lock().unwrap().session.state_version(), change);
    // The session command routes report it as well.
    let (breaks, _) = post_json(
        &state,
        "/api/chapter-breaks",
        &sid_b,
        r#"{"rule":"numeral"}"#,
    );
    assert!(breaks.starts_with("HTTP/1.1 200 OK"), "{breaks}");
    assert!(breaks.contains(&format!("X-Quire-Library-Revision: {change}\r\n")));

    // Session A removes `star-orn` -> Session B immediately sees 404 and drops it from custom_assets!
    let rm_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "remove_local_asset",
            "arguments": {
                "category": "ornaments",
                "asset_id": "star-orn"
            }
        }
    })
    .to_string();
    let rm_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rm_body}",
            rm_body.len()
        ),
    );
    assert!(rm_resp.starts_with("HTTP/1.1 200 OK"), "{rm_resp}");

    let thumbnail = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=star-orn&preview=1 HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\n\r\n"
        ),
    );
    assert!(
        thumbnail.starts_with("HTTP/1.1 204 No Content"),
        "{thumbnail}"
    );
    assert!(thumbnail.contains("Cache-Control: no-store"));
    assert!(thumbnail.contains("X-Quire-Book-Asset-Revision: 0\r\n"));
    assert!(srv_b.lock().unwrap().session.state_version() > change);

    let b_after = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=star-orn HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\n\r\n"
        ),
    );
    assert!(b_after.starts_with("HTTP/1.1 404 Not Found"), "{b_after}");
    assert!(!srv_b.lock().unwrap().session.has_custom_asset("star-orn"));

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn server_refuses_to_bind_non_loopback_addresses() {
    for (valid, expected) in [
        ("127.0.0.1", IpAddr::V4(Ipv4Addr::LOCALHOST)),
        ("localhost", IpAddr::V4(Ipv4Addr::LOCALHOST)),
        ("::ffff:127.0.0.1", IpAddr::V4(Ipv4Addr::LOCALHOST)),
        ("[::ffff:127.0.0.1]", IpAddr::V4(Ipv4Addr::LOCALHOST)),
        ("::1", IpAddr::V6(Ipv6Addr::LOCALHOST)),
        ("[::1]", IpAddr::V6(Ipv6Addr::LOCALHOST)),
    ] {
        let ip = validate_loopback_bind_host(valid, 7420)
            .unwrap_or_else(|e| panic!("expected loopback host {valid} to be accepted: {e}"));
        assert_eq!(ip, expected, "{valid} -> {ip}");
    }
    assert_eq!(
        format_loopback_base_url(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8080)),
        "http://127.0.0.1:8080"
    );
    assert_eq!(
        format_loopback_base_url(SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), 8080)),
        "http://[::1]:8080"
    );

    for rejected in [
        "0.0.0.0",
        "::",
        "[::]",
        "127.0.0.2",
        "192.168.1.10",
        "10.0.0.1",
        "example.com",
    ] {
        let err = run_http_server(HttpServerOptions {
            host: rejected.into(),
            port: 8123,
            verbose: false,
            open_browser: false,
            fallback_port_on_busy: false,
        })
        .expect_err(&format!(
            "non-loopback bind host {rejected} must be refused"
        ));
        assert!(
            err.contains("refusing to bind non-loopback address"),
            "unexpected error for {rejected}: {err}"
        );
        assert!(
            err.contains("8123:127.0.0.1:8123"),
            "bind refusal should echo requested port: {err}"
        );
    }
}

#[test]
fn http_security_hardening_loopback_origin_host_rebinding_session_id_and_body_caps() {
    let (tmp_root, host) = temp_host("security");
    let loop_state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // Cross-origin and non-loopback Origin requests must be rejected with 403 and NO ACAO header.
    for bad_origin in [
        "https://evil.example",
        "http://evil.example:7420",
        "http://192.168.1.10:7420",
        "null",
        "file://",
        "chrome-extension://abcdef",
        "http://localhost:3000",
        "http://[::1].evil.example:7420",
    ] {
        let resp = send_raw_http(
            &loop_state,
            &format!(
                "OPTIONS /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: {bad_origin}\r\n\r\n"
            ),
        );
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for Origin={bad_origin}, got: {resp}"
        );
        assert!(!resp.contains("Access-Control-Allow-Origin"));
    }

    // Bad Origin is also rejected on POST /api/shutdown, GET /api/theme.css, and POST /mcp.
    for req in [
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: https://evil.example\r\nContent-Length: 0\r\n\r\n",
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: https://evil.example\r\n\r\n",
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: https://evil.example\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}",
    ] {
        let resp = send_raw_http(&loop_state, req);
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for cross-origin request, got: {resp}"
        );
        assert!(!resp.contains("Access-Control-Allow-Origin"));
    }

    // Legitimate same-port loopback Origin passes with exact ACAO echo.
    let ok_origin = send_raw_http(
        &loop_state,
        "OPTIONS /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: http://localhost:7420\r\n\r\n",
    );
    assert!(ok_origin.starts_with("HTTP/1.1 204 No Content"));
    assert!(ok_origin.contains("Access-Control-Allow-Origin: http://localhost:7420"));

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

    // Huge Content-Length on GET /health or POST /health is rejected immediately without reading body.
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

    // Oversized POST /mcp (>16 MiB) is rejected upfront with 413 guiding to /api/upload.
    let huge_mcp = send_raw_http(
        &loop_state,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 20000000\r\n\r\n",
    );
    assert!(huge_mcp.starts_with("HTTP/1.1 413 Payload Too Large"));
    assert!(huge_mcp.contains("/api/upload"));

    // HTTP/1.1 header hardening: missing/duplicate Host -> 400; duplicate Content-Length -> 400.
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

    // SVG hardening: /api/files and /api/asset serve SVG with sandboxed CSP to block same-origin XSS.
    let (file_sid, _) = loop_state.create_session().unwrap();
    let (tok, _) = loop_state
        .files
        .put(
            &file_sid,
            "preview.svg",
            "image/svg+xml",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
        )
        .unwrap();
    let svg_file = send_raw_http(
        &loop_state,
        &format!(
            "GET /api/files/{tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {file_sid}\r\n\r\n"
        ),
    );
    assert!(svg_file.starts_with("HTTP/1.1 200 OK"), "{svg_file}");
    assert!(
        svg_file.contains("Content-Security-Policy: default-src 'none';"),
        "missing sandboxed CSP on /api/files: {svg_file}"
    );
    assert!(svg_file.contains("sandbox"));

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn impose_preview_accepts_the_stored_spec_of_a_calibrated_turned_sheet() {
    let (tmp_root, host) = temp_host("impose-preview-calibrated");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    // What the core stores once a calibrated sheet turns, and the Studio sends back as is.
    let spec = ImpositionSpec {
        back_offset_x_mm: 1.5,
        print_offset_y_mm: -0.5,
        calibrated_portrait: Some(false),
        ..ImpositionSpec::default()
    }
    .turned();
    let spec_json = serde_json::to_value(&spec).unwrap();
    assert_eq!(spec_json["calibrated_portrait"], false);
    let body = serde_json::json!({ "spec": spec_json }).to_string();
    let resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    // The preview reads the field: the sheet was calibrated landscape and now prints portrait.
    let json_body = resp.split("\r\n\r\n").nth(1).unwrap_or("");
    let parsed: serde_json::Value = serde_json::from_str(json_body).unwrap();
    let codes: Vec<&str> = parsed["structured_warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|w| w["code"].as_str())
        .collect();
    assert!(codes.contains(&"calibration_sheet_turned"), "{codes:?}");
    let _ = fs::remove_dir_all(tmp_root);
}

#[test]
fn impose_preview_endpoint_returns_geometry_and_summary() {
    let (tmp_root, host) = temp_host("impose-preview");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let body = serde_json::json!({
        "spec": ImpositionSpec::default(),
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

    // A PDF preview must never fall back to schematic geometry after losing the project.
    let (sid, _) = state.create_session().unwrap();
    let session_header = format!("Mcp-Session-Id: {sid}\r\n");
    for (header, volume_id, code) in [
        ("", 1, "invalid_input"),
        ("Mcp-Session-Id: expired\r\n", 1, "session_expired"),
        (session_header.as_str(), 1, "no_project"),
        (session_header.as_str(), 0, "invalid_input"),
    ] {
        let pdf_body = serde_json::json!({
            "spec": ImpositionSpec::default(),
            "source_volume_id": volume_id,
        })
        .to_string();
        let response = send_raw_http(
            &state,
            &format!(
                "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n{header}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{pdf_body}",
                pdf_body.len()
            ),
        );
        assert!(response.starts_with("HTTP/1.1 4"), "{response}");
        let error: serde_json::Value =
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(error["code"], code, "{response}");
    }

    // Negative sheet dimensions and extreme logical_pages must return 400 Bad Request cleanly.
    let bad_spec = ImpositionSpec {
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
        "spec": ImpositionSpec::default(),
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

    // Light table + margin_inner_mm emit structured creep_excessive warning and light_table payload.
    let auto_spec = ImpositionSpec {
        sheets_per_signature: 16,
        creep_mode: quire_core::model::CreepMode::Auto,
        ..Default::default()
    };
    let rich_body = serde_json::json!({
        "spec": auto_spec,
        "query": {
            "logical_pages": 64,
            "caliper_mm": 0.4,
            "margin_inner_mm": 6.0,
            "include_light_table": true
        }
    })
    .to_string();
    let rich_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rich_body}",
            rich_body.len()
        ),
    );
    assert!(rich_resp.starts_with("HTTP/1.1 200 OK"), "{rich_resp}");
    let rich_parsed: serde_json::Value =
        serde_json::from_str(rich_resp.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
    assert!(rich_parsed["light_table"].is_object());
    assert!(
        rich_parsed["summary"]["effective_creep_mm"]
            .as_f64()
            .unwrap_or(0.0)
            > 5.0
    );
    assert!(
        rich_parsed["structured_warnings"]
            .as_array()
            .is_some_and(|ws| ws.iter().any(|w| w["code"] == "creep_excessive"))
    );

    // Unknown preview query keys are rejected loudly (`deny_unknown_fields`).
    let stale_key_body = serde_json::json!({
        "spec": ImpositionSpec::default(),
        "query": { "include_registration_front": true }
    })
    .to_string();
    let stale_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{stale_key_body}",
            stale_key_body.len()
        ),
    );
    assert!(
        stale_resp.starts_with("HTTP/1.1 400 Bad Request"),
        "{stale_resp}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

fn send_dispatched_http(state: &Arc<HttpAppState>, raw_req: Option<&str>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        dispatch_accepted_connection(stream, &st);
    });
    let mut client = TcpStream::connect(addr).unwrap();
    if let Some(req) = raw_req {
        client.write_all(req.as_bytes()).unwrap();
        client.flush().unwrap();
        let _ = client.shutdown(std::net::Shutdown::Write);
    }
    let mut resp = String::new();
    client.read_to_string(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
}

#[test]
fn connection_pool_caps_concurrent_connections_and_recovers() {
    let (tmp_root, host) = temp_host("conn-pool");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let mut guards = Vec::new();
    for _ in 0..MAX_CONNS {
        guards.push(
            state
                .try_acquire_conn()
                .expect("connection slot within MAX_CONNS"),
        );
    }
    assert_eq!(state.total_active_conns(), MAX_CONNS);
    assert!(state.try_acquire_conn().is_none());

    let rejected = send_dispatched_http(&state, None);
    assert!(
        rejected.starts_with("HTTP/1.1 503 Service Unavailable"),
        "over-capacity connection must get 503: {rejected}"
    );

    drop(guards);
    assert_eq!(state.total_active_conns(), 0);

    let ok = send_dispatched_http(
        &state,
        Some("GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n"),
    );
    assert!(
        ok.starts_with("HTTP/1.1 200 OK"),
        "pool must recover cleanly once connections drop: {ok}"
    );
    let settle_deadline = Instant::now() + Duration::from_secs(2);
    while state.total_active_conns() > 0 && Instant::now() < settle_deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.total_active_conns(), 0);

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_raw_socket_parser_strictness_and_length_required() {
    let (tmp_root, host) = temp_host("parser-strict");
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let state = Arc::new(
        HttpAppState::new(test_endpoints(), false, Arc::clone(&shutdown_flag), host).unwrap(),
    );

    // 1. POST /mcp with a body and no Content-Length -> 411 Length Required (not 200!).
    let mcp_body_no_cl = send_raw_http(
        &state,
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\n\r\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}",
    );
    assert!(
        mcp_body_no_cl.starts_with("HTTP/1.1 411 Length Required"),
        "POST /mcp without Content-Length must return 411: {mcp_body_no_cl}"
    );

    // Sibling body-required POST routes also require Content-Length -> 411.
    for path in [
        "/mcp",
        "/api/upload?filename=a.epub",
        "/api/theme.css",
        "/api/impose/preview",
    ] {
        let resp = send_raw_http(
            &state,
            &format!("POST {path} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 411 Length Required"),
            "POST {path} without Content-Length must return 411: {resp}"
        );
    }

    // POST /api/shutdown without Content-Length is rejected with 411 if trailing body bytes exist,
    // and succeeds with 200 OK when genuinely empty (e.g. fetch('/api/shutdown', { method: 'POST' })).
    let shutdown_with_body_no_cl = send_raw_http(
        &state,
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n{}",
    );
    assert!(
        shutdown_with_body_no_cl.starts_with("HTTP/1.1 411 Length Required"),
        "POST /api/shutdown with body and no Content-Length must return 411: {shutdown_with_body_no_cl}"
    );
    assert!(!shutdown_flag.load(Ordering::SeqCst));

    let shutdown_empty_no_cl = send_raw_http(
        &state,
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        shutdown_empty_no_cl.starts_with("HTTP/1.1 200 OK"),
        "empty POST /api/shutdown without Content-Length should succeed: {shutdown_empty_no_cl}"
    );
    assert!(shutdown_flag.load(Ordering::SeqCst));

    // 2. Non-decimal Content-Length values -> 400 Bad Request.
    for bad_cl in ["+40", "-5", "10, 10", "1 0", ""] {
        let resp = send_raw_http(
            &state,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: {bad_cl}\r\n\r\n"
            ),
        );
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request"),
            "Content-Length '{bad_cl}' must return 400: {resp}"
        );
    }

    // 3. Duplicate Mcp-Session-Id (same, different, or empty + value) -> 400 Bad Request.
    for dup_sid_req in [
        "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-aaa\r\nMcp-Session-Id: quire-aaa\r\n\r\n",
        "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-aaa\r\nMcp-Session-Id: quire-bbb\r\n\r\n",
        "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: \r\nMcp-Session-Id: quire-bbb\r\n\r\n",
    ] {
        let resp = send_raw_http(&state, dup_sid_req);
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request"),
            "duplicate Mcp-Session-Id must return 400: {resp}"
        );
    }

    // Sibling duplicate security headers: Origin and empty+value Host -> 400.
    let dup_origin = send_raw_http(
        &state,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: http://127.0.0.1:7420\r\nOrigin: http://127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        dup_origin.starts_with("HTTP/1.1 400 Bad Request"),
        "duplicate Origin must return 400: {dup_origin}"
    );

    let dup_empty_host = send_raw_http(
        &state,
        "GET /health HTTP/1.1\r\nHost: \r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        dup_empty_host.starts_with("HTTP/1.1 400 Bad Request"),
        "duplicate Host (empty + value) must return 400: {dup_empty_host}"
    );

    // 4. Unknown HTTP versions and malformed request lines -> 400 Bad Request.
    for bad_req_line in [
        "GET /health FOO/9",
        "GET /health HTTP/2",
        "GET /health http/1.1",
        "GET /health HTTP/1.1 EXTRA",
        "GET /health",
        "GET health HTTP/1.1",
        "GET * HTTP/1.1",
        "G@T /health HTTP/1.1",
        " GET /health HTTP/1.1",
        "GET  /health HTTP/1.1",
    ] {
        let resp = send_raw_http(
            &state,
            &format!("{bad_req_line}\r\nHost: 127.0.0.1:7420\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request"),
            "malformed request line '{bad_req_line}' must return 400: {resp}"
        );
    }

    // Valid OPTIONS * HTTP/1.1 and HTTP/1.0 remain accepted.
    let opt_star = send_raw_http(&state, "OPTIONS * HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n");
    assert!(
        opt_star.starts_with("HTTP/1.1 204 No Content"),
        "OPTIONS * should succeed: {opt_star}"
    );
    let http10 = send_raw_http(&state, "GET /health HTTP/1.0\r\n\r\n");
    assert!(
        http10.starts_with("HTTP/1.1 200 OK"),
        "HTTP/1.0 GET /health should succeed: {http10}"
    );

    // 5. Malformed header lines (missing colon, whitespace before colon, empty name) -> 400.
    for bad_hdr in [
        "MalformedHeaderWithoutColon",
        "X-Space-Before-Colon : value",
        " X-Leading-Space: value",
        ": empty-name",
        "Bad(Name): value",
    ] {
        let resp = send_raw_http(
            &state,
            &format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n{bad_hdr}\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request"),
            "malformed header '{bad_hdr}' must return 400: {resp}"
        );
    }

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn upload_and_download_tokens_are_session_scoped_and_revoked_on_delete_mcp() {
    let (tmp_root, host) = temp_host("session-scoped-files");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let (sid_a, _) = state.create_session().unwrap();
    let (sid_b, _) = state.create_session().unwrap();

    // 1. POST /api/upload requires a valid Mcp-Session-Id.
    let no_sid_upload = send_raw_http(
        &state,
        "POST /api/upload?filename=a.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 4\r\n\r\ntest",
    );
    assert!(
        no_sid_upload.starts_with("HTTP/1.1 400 Bad Request"),
        "POST /api/upload without session must return 400: {no_sid_upload}"
    );
    let bad_sid_upload = send_raw_http(
        &state,
        "POST /api/upload?filename=a.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-missing\r\nContent-Length: 4\r\n\r\ntest",
    );
    assert!(
        bad_sid_upload.starts_with("HTTP/1.1 404 Not Found"),
        "POST /api/upload with unknown session must return 404: {bad_sid_upload}"
    );

    // 2. Session A uploads an SVG; Session A can download it, Session B and unauthenticated requests cannot.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8"/></svg>"#;
    let upload_a = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=a.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\nContent-Length: {}\r\n\r\n{svg}",
            svg.len()
        ),
    );
    assert!(upload_a.starts_with("HTTP/1.1 200 OK"), "{upload_a}");
    let upload_a_json: serde_json::Value =
        serde_json::from_str(upload_a.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let tok_a = upload_a_json["upload_id"].as_str().unwrap().to_string();
    let path_a = state
        .files
        .get_for_session(&tok_a, &sid_a)
        .expect("stored file for session A")
        .path;
    assert!(path_a.exists());

    // Session B also uploads its own file so we can prove closing A does not revoke B.
    let upload_b = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=b.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\nContent-Length: {}\r\n\r\n{svg}",
            svg.len()
        ),
    );
    assert!(upload_b.starts_with("HTTP/1.1 200 OK"), "{upload_b}");
    let upload_b_json: serde_json::Value =
        serde_json::from_str(upload_b.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let tok_b = upload_b_json["upload_id"].as_str().unwrap().to_string();

    // Missing session header on GET /api/files -> 400.
    let get_no_sid = send_raw_http(
        &state,
        &format!("GET /api/files/{tok_a} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n"),
    );
    assert!(
        get_no_sid.starts_with("HTTP/1.1 400 Bad Request"),
        "GET /api/files without session must return 400: {get_no_sid}"
    );

    // Cross-session download of Session A's token using Session B's header -> 404.
    let get_cross_sid = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{tok_a} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\n\r\n"
        ),
    );
    assert!(
        get_cross_sid.starts_with("HTTP/1.1 404 Not Found"),
        "cross-session GET /api/files must return 404: {get_cross_sid}"
    );

    // Cross-session MCP tool consumption of Session A's upload_id from Session B -> error.
    let steal_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "register_local_asset",
            "arguments": {
                "category": "ornaments",
                "asset_id": "stolen",
                "upload_id": tok_a
            }
        }
    })
    .to_string();
    let steal_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{steal_body}",
            steal_body.len()
        ),
    );
    assert!(steal_resp.starts_with("HTTP/1.1 200 OK"), "{steal_resp}");
    assert!(
        steal_resp.contains("\"isError\":true"),
        "cross-session upload_id must be rejected: {steal_resp}"
    );

    // Owner Session A downloads its own upload and also generates a downloadable calibration sheet.
    let get_owner = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{tok_a} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\n\r\n"
        ),
    );
    assert!(get_owner.starts_with("HTTP/1.1 200 OK"), "{get_owner}");

    let cal_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "generate_calibration_sheet", "arguments": {} }
    })
    .to_string();
    let cal_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{cal_body}",
            cal_body.len()
        ),
    );
    assert!(cal_resp.starts_with("HTTP/1.1 200 OK"), "{cal_resp}");
    let cal_rpc: serde_json::Value =
        serde_json::from_str(cal_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let cal_payload: serde_json::Value =
        serde_json::from_str(cal_rpc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let cal_tok = cal_payload["download_url"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let cal_path = state
        .files
        .get_for_session(&cal_tok, &sid_a)
        .expect("calibration download token for session A")
        .path;
    assert!(cal_path.exists());

    // 3. DELETE /mcp closes Session A and immediately revokes both its upload and download tokens.
    let del_a = send_raw_http(
        &state,
        &format!("DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\n\r\n"),
    );
    assert!(del_a.starts_with("HTTP/1.1 200 OK"), "{del_a}");
    assert!(del_a.contains("\"closed\":true"), "{del_a}");
    assert!(state.files.get_for_session(&tok_a, &sid_a).is_none());
    assert!(state.files.get_for_session(&cal_tok, &sid_a).is_none());
    assert!(
        !path_a.exists(),
        "upload file must be deleted on session close"
    );
    assert!(
        !cal_path.exists(),
        "download artifact must be deleted on session close"
    );

    let after_close = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{cal_tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_a}\r\n\r\n"
        ),
    );
    assert!(
        after_close.starts_with("HTTP/1.1 404 Not Found"),
        "revoked download token must return 404: {after_close}"
    );

    // Session B's file stays intact.
    let get_b = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{tok_b} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid_b}\r\n\r\n"
        ),
    );
    assert!(get_b.starts_with("HTTP/1.1 200 OK"), "{get_b}");

    let _ = fs::remove_dir_all(&tmp_root);
}

fn one_chapter_archive() -> Vec<u8> {
    one_chapter_archive_with_assets(AssetStore::default())
}

fn one_chapter_archive_with_assets(assets: AssetStore) -> Vec<u8> {
    export_project_archive(&Project::from_work(Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: Vec::new(),
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    }))
    .unwrap()
}

/// Poisons a session lock the way a panicking thread holding it would. `resume_unwind` skips
/// the panic hook, so the test log stays clean.
fn poison_session(srv: &SharedSession) {
    let srv = Arc::clone(srv);
    let _ = std::thread::spawn(move || {
        let _guard = srv.lock().unwrap();
        std::panic::resume_unwind(Box::new("poisoned by test"));
    })
    .join();
}

#[test]
fn session_wrapper_drops_panicked_and_poisoned_sessions_on_every_route() {
    const INVALIDATED: &str = "session state invalidated; re-initialize session";
    let (tmp_root, host) = temp_host("with-session");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // 1. A panic inside the wrapper is answered with a 500 on the same connection. The session
    //    and its tokens are gone, and the lock is poisoned for any request still holding it.
    let (sid, srv) = state.create_session().unwrap();
    let (token, stored) = state
        .files
        .put(&sid, "a.bin", "application/octet-stream", b"x")
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server_side, _) = listener.accept().unwrap();
    let outcome = with_session(&state, &sid, &srv, |_server| -> u32 {
        std::panic::resume_unwind(Box::new("handler panic"))
    });
    let rejection = outcome.expect_err("a panic turns the request down");
    rejection.write(&mut server_side, None).unwrap();
    drop(server_side);
    let mut resp = String::new();
    client.read_to_string(&mut resp).unwrap();
    assert!(
        resp.starts_with("HTTP/1.1 500 Internal Server Error"),
        "{resp}"
    );
    assert!(resp.contains(INVALIDATED), "{resp}");
    assert!(state.get_session(&sid).is_none());
    assert!(state.files.get_for_session(&token, &sid).is_none());
    assert!(!stored.path.exists(), "tokens are revoked with the session");
    assert!(
        srv.lock().is_err(),
        "the panic must poison the session lock"
    );

    // A closure that returns normally yields its value and keeps the session.
    let (ok_sid, ok_srv) = state.create_session().unwrap();
    let outcome = with_session(&state, &ok_sid, &ok_srv, |server| {
        server.session.has_project()
    });
    assert!(matches!(outcome, Ok(false)));
    assert!(state.get_session(&ok_sid).is_some());

    // 2. Every route that touches a session applies the same policy to a poisoned lock.
    let routes = [
        ("POST", "/api/close", ""),
        ("GET", "/api/asset?id=missing", ""),
        (
            "POST",
            "/mcp",
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        ),
        (
            "POST",
            "/api/split-paragraph",
            r#"{"node_id":1,"block_index":1,"char_offset":3}"#,
        ),
        (
            "POST",
            "/api/join-paragraph",
            r#"{"node_id":1,"block_index":1}"#,
        ),
        (
            "POST",
            "/api/move-figure",
            r#"{"node_id":1,"block_index":1,"direction":"up"}"#,
        ),
        ("POST", "/api/chapter-breaks", r#"{"rule":"chapter_label"}"#),
        (
            "POST",
            "/api/set-nodes-excluded",
            r#"{"node_ids":[1],"excluded":true}"#,
        ),
        (
            "POST",
            "/api/split-at",
            r#"{"points":[{"node_id":1,"block_index":1}]}"#,
        ),
        ("POST", "/api/replace-text", FIND_WORDS),
        ("POST", "/api/smart-typography", CLEAN_QUOTES),
    ];
    for (method, target, body) in routes {
        let (sid, srv) = state.create_session().unwrap();
        let (token, stored) = state
            .files
            .put(&sid, "a.bin", "application/octet-stream", b"x")
            .unwrap();
        poison_session(&srv);
        let length = if method == "POST" {
            format!("Content-Length: {}\r\n", body.len())
        } else {
            String::new()
        };
        let request = format!(
            "{method} {target} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n{length}\r\n{body}"
        );

        let resp = send_raw_http(&state, &request);
        assert!(
            resp.starts_with("HTTP/1.1 500 Internal Server Error"),
            "{method} {target}: {resp}"
        );
        assert!(resp.contains(INVALIDATED), "{method} {target}: {resp}");
        assert!(
            state.get_session(&sid).is_none(),
            "{method} {target} must remove the poisoned session"
        );
        assert!(
            state.files.get_for_session(&token, &sid).is_none() && !stored.path.exists(),
            "{method} {target} must revoke the session's tokens"
        );

        // The id no longer resolves, so a retry is told to start over.
        let retry = send_raw_http(&state, &request);
        assert!(
            retry.starts_with("HTTP/1.1 404 Not Found"),
            "{method} {target} retry: {retry}"
        );
    }

    let _ = fs::remove_dir_all(&tmp_root);
}

/// The shortest bodies the review routes of the Studio take.
const FIND_WORDS: &str =
    r#"{"find":"words","options":{"case_sensitive":true,"include_titles":false},"dry_run":true}"#;
const CLEAN_QUOTES: &str = r#"{"options":{},"dry_run":true}"#;

fn post_json(
    state: &Arc<HttpAppState>,
    path: &str,
    sid: &str,
    body: &str,
) -> (String, serde_json::Value) {
    let resp = send_raw_http(
        state,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        ),
    );
    let json = serde_json::from_str(resp.split_once("\r\n\r\n").map_or("", |(_, b)| b))
        .unwrap_or(serde_json::Value::Null);
    (resp, json)
}

#[test]
fn chapter_routes_edit_the_session_and_refuse_pdf_projects() {
    use quire_core::model::{Block, Inline};
    use serde_json::json;

    let (tmp_root, host) = temp_host("chapter-routes");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let para = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
    let mut assets = AssetStore::default();
    let asset_id = assets.insert(
        "plate",
        "image/svg+xml",
        br#"<svg xmlns="http://www.w3.org/2000/svg"/>"#.to_vec(),
    );
    let archive = export_project_archive(&Project::from_work(Work {
        assets,
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Serial".into(),
            blocks: vec![
                para("Opening words."),
                Block::Image {
                    asset_id,
                    alt: "Plate".into(),
                    caption: None,
                },
                para("Chapter 2"),
                para("Middle words."),
                para("Chapter 3"),
                para("Closing words."),
            ],
            children: Vec::new(),
        }],
        ..Default::default()
    }))
    .unwrap();
    let (sid, srv) = state.create_session().unwrap();
    srv.lock()
        .unwrap()
        .session
        .load_project_archive(&archive)
        .unwrap();

    for (path, mut args, target) in [
        (
            "/api/split-paragraph",
            json!({"node_id":1,"block_index":0,"char_offset":7}),
            1,
        ),
        (
            "/api/join-paragraph",
            json!({"node_id":1,"block_index":1}),
            0,
        ),
        (
            "/api/move-figure",
            json!({"node_id":1,"block_index":1,"direction":"up"}),
            0,
        ),
    ] {
        args["expected_state_version"] = json!(srv.lock().unwrap().session.state_version());
        let body = args.to_string();
        let (resp, repaired) = post_json(&state, path, &sid, &body);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{path}: {resp}");
        assert_eq!(repaired["block_index"], target);
        let (resp, error) = post_json(&state, path, &sid, &body);
        assert!(
            resp.starts_with("HTTP/1.1 400 Bad Request"),
            "{path}: {resp}"
        );
        assert_eq!(error["code"], "stale_preview");
    }

    let (resp, report) = post_json(
        &state,
        "/api/chapter-breaks",
        &sid,
        r#"{"rule":"chapter_label"}"#,
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(report["total_candidates"], 2);
    let points: Vec<serde_json::Value> = report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| serde_json::json!({ "node_id": c["node_id"], "block_index": c["block_index"] }))
        .collect();
    let version = report["state_version"].as_u64().unwrap();

    let preview_body = serde_json::json!({
        "points": points,
        "expected_state_version": version,
        "dry_run": true,
    })
    .to_string();
    let (resp, preview) = post_json(&state, "/api/split-at", &sid, &preview_body);
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(preview["nodes_created"], 2);
    assert_eq!(preview["state_version"], version);
    assert_eq!(srv.lock().unwrap().session.state_version(), version);

    let split_body =
        serde_json::json!({ "points": points, "expected_state_version": version }).to_string();
    let (resp, split) = post_json(&state, "/api/split-at", &sid, &split_body);
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(split["nodes_created"], 2);
    assert_eq!(split["chapters"][2]["title"], "Chapter 3");
    assert_eq!(split["chapters"], preview["chapters"]);
    assert_eq!(
        srv.lock().unwrap().session.state_version(),
        split["state_version"].as_u64().unwrap()
    );

    // A volume-sized scope fits the route as it fits WASM; an empty one reads nothing.
    let wide = serde_json::json!({
        "rule": "chapter_label",
        "scope_node_ids": vec![1; 20_000],
    })
    .to_string();
    assert!(wide.len() > 16 * 1024);
    for (scope, total) in [
        (wide.as_str(), 0),
        (r#"{"rule":"numeral","scope_node_ids":[]}"#, 0),
    ] {
        let (resp, report) = post_json(&state, "/api/chapter-breaks", &sid, scope);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        assert_eq!(report["total_candidates"], total);
    }

    let exclude = serde_json::json!({
        "node_ids": [split["chapters"][1]["node_id"], split["chapters"][2]["node_id"]],
        "excluded": true,
    });
    let (resp, changed) = post_json(
        &state,
        "/api/set-nodes-excluded",
        &sid,
        &exclude.to_string(),
    );
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(changed["updated"], 2);
    let (resp, error) = post_json(
        &state,
        "/api/set-nodes-excluded",
        &sid,
        r#"{"node_ids":[1],"excluded":true}"#,
    );
    assert!(resp.starts_with("HTTP/1.1 400"), "{resp}");
    assert_eq!(error["reason"], "would_empty_book");

    for (path, body, code) in [
        ("/api/split-at", split_body.as_str(), "stale_preview"),
        (
            "/api/split-at",
            r#"{"points":[{"node_id":1,"block_index":1}],"extra":1}"#,
            "invalid_input",
        ),
        (
            "/api/chapter-breaks",
            r#"{"rule":{"regex":{"pattern":"("}}}"#,
            "invalid_input",
        ),
        (
            "/api/chapter-breaks",
            r#"{"rule":"chapter_label","scope_node_ids":[42]}"#,
            "node_not_found",
        ),
    ] {
        let (resp, error) = post_json(&state, path, &sid, body);
        assert!(resp.starts_with("HTTP/1.1 4"), "{path} {body}: {resp}");
        assert_eq!(error["code"], code, "{path} {body}: {resp}");
    }

    // A pattern fails in a search of the Studio in the words a chapter-break rule uses.
    let fault =
        |path: &str, body: serde_json::Value| post_json(&state, path, &sid, &body.to_string()).1;
    let rule = fault(
        "/api/chapter-breaks",
        json!({ "rule": { "regex": { "pattern": "(a" } } }),
    );
    let search = fault(
        "/api/replace-text",
        json!({
            "find": "(a",
            "options": { "case_sensitive": true, "include_titles": false, "regex": true },
            "dry_run": true,
        }),
    );
    assert_eq!(rule["reason"], "invalid_pattern");
    for field in ["error", "code", "reason", "causes"] {
        assert_eq!(rule[field], search[field], "{field}");
    }

    let pdf =
        quire_core::impose::generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    let (pdf_sid, pdf_srv) = state.create_session().unwrap();
    pdf_srv
        .lock()
        .unwrap()
        .session
        .import_pdf(Some("scan.pdf"), pdf)
        .unwrap();
    for (path, body) in [
        (
            "/api/split-paragraph",
            r#"{"node_id":1,"block_index":0,"char_offset":3}"#,
        ),
        ("/api/join-paragraph", r#"{"node_id":1,"block_index":1}"#),
        (
            "/api/move-figure",
            r#"{"node_id":1,"block_index":1,"direction":"up"}"#,
        ),
        ("/api/chapter-breaks", r#"{"rule":"chapter_label"}"#),
        (
            "/api/set-nodes-excluded",
            r#"{"node_ids":[1],"excluded":true}"#,
        ),
        (
            "/api/split-at",
            r#"{"points":[{"node_id":1,"block_index":1}]}"#,
        ),
        ("/api/replace-text", FIND_WORDS),
        ("/api/smart-typography", CLEAN_QUOTES),
    ] {
        let (resp, error) = post_json(&state, path, &pdf_sid, body);
        assert!(resp.starts_with("HTTP/1.1 4"), "{path}: {resp}");
        assert_eq!(error["code"], "unsupported_for_pdf", "{path}: {resp}");
    }
    let _ = fs::remove_dir_all(&tmp_root);
}

/// The Studio asks for more than the tools offer: to page inside a block with thousands of changes,
/// and to edit a part without its chapters. What both offer has one answer.
#[test]
fn review_routes_answer_as_their_tools_do_and_take_the_options_of_the_studio() {
    use quire_core::edit::{MAX_SAMPLE_LIMIT, parse_inlines_markup};
    use quire_core::model::Block;
    use serde_json::{Value, json};

    let (tmp_root, host) = temp_host("review-routes");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let chapter = |id: u32, markup: &str| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("\"Boards\" {id}"),
        blocks: vec![Block::paragraph(parse_inlines_markup(markup).unwrap())],
        children: Vec::new(),
    };
    let archive = export_project_archive(&Project::from_work(Work {
        tree: vec![LiteraryNode {
            kind: NodeKind::Part,
            blocks: Vec::new(),
            children: vec![
                chapter(2, "\"Sewn\" on <i>\"five\"</i> cords."),
                chapter(3, "\"Glued\" on."),
            ],
            ..chapter(1, "")
        }],
        ..Default::default()
    }))
    .unwrap();
    let (sid, srv) = state.create_session().unwrap();
    (srv.lock().unwrap().session)
        .load_project_archive(&archive)
        .unwrap();
    let route = |path: &str, body: &Value| post_json(&state, path, &sid, &body.to_string());
    let tool = |name: &str, arguments: Value| {
        let call = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": name,
            "arguments": arguments,
        } });
        route("/mcp", &call).1["result"].take()
    };
    let answer = |name: &str, arguments: &Value| -> Value {
        let result = tool(name, arguments.clone());
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let samples = json!({ "node_id": 2, "limit": 5 });
    let skip = json!([{ "node_id": 2, "block_index": 0, "ordinal": 1 }]);

    let mut edit = json!({
        "scope_node_ids": [2],
        "find": "\"",
        "replace": "'",
        "options": {
            "case_sensitive": true, "include_titles": true, "samples": samples, "skip": skip,
        },
        "dry_run": true,
    });
    let mut arguments = json!({
        "scope_node_ids": [2], "find": "\"", "replace": "'", "case_sensitive": true,
        "include_titles": true, "samples": samples, "skip": skip, "dry_run": true,
    });
    let (resp, dry) = route("/api/replace-text", &edit);
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(dry["replacements"], 5);
    assert_eq!(dry, answer("replace_text", &arguments));
    // Without a replacement both search.
    for body in [&mut edit, &mut arguments] {
        body.as_object_mut().unwrap().remove("replace");
    }
    let (_, found) = route("/api/replace-text", &edit);
    assert_eq!(
        (&found["matches"], &found["replacements"]),
        (&json!(5), &json!(0))
    );
    assert_eq!(found, answer("replace_text", &arguments));

    let clean = json!({
        "options": { "samples": samples, "skip": skip, "rules": ["double_quotes"] },
        "dry_run": true,
    });
    let arguments_of_clean = json!({
        "samples": samples, "skip": skip, "rules": ["double_quotes"], "dry_run": true,
    });
    let (resp, dry) = route("/api/smart-typography", &clean);
    assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
    assert_eq!(dry["substitutions"], 11);
    assert_eq!(dry, answer("smart_typography", &arguments_of_clean));

    // The third quotation mark of the block, though a page of the report could begin with it.
    edit["options"]["samples"] = json!({
        "node_id": 2, "block_start": 0, "block_end": 1, "occurrence_offset": 1,
    });
    let (_, rest) = route("/api/replace-text", &edit);
    let sample = &rest["samples"][0];
    assert_eq!(
        (&sample["occurrence_offset"], &sample["count"]),
        (&json!(1), &json!(3))
    );
    let listed: Vec<&Value> = (sample["segments"].as_array().unwrap().iter())
        .filter_map(|segment| segment.get("ordinal"))
        .collect();
    assert_eq!(listed, [2, 3]);
    arguments["samples"] = edit["options"]["samples"].clone();
    let refused = tool("replace_text", arguments);
    assert_eq!(refused["_meta"]["quire_error"]["code"], "invalid_input");

    // Too many samples are refused with one error, before anything is written.
    let samples = json!({ "limit": MAX_SAMPLE_LIMIT + 1 });
    let range = json!({ "field": "samples.limit", "min": 0.0, "max": 200.0, "got": 201.0 });
    let book = || {
        let session = &srv.lock().unwrap().session;
        let archive = export_project_archive(session.project().unwrap()).unwrap();
        (session.state_version(), session.undo_depth(), archive)
    };
    let before = book();
    for (path, name, words, options) in [
        (
            "/api/replace-text",
            "replace_text",
            json!({ "find": "\"", "replace": "'" }),
            json!({ "case_sensitive": true, "include_titles": true, "samples": samples }),
        ),
        (
            "/api/smart-typography",
            "smart_typography",
            json!({}),
            json!({ "samples": samples }),
        ),
    ] {
        let (mut body, mut arguments) = (words.clone(), words);
        body["options"] = options;
        body["dry_run"] = json!(false);
        arguments["samples"] = samples.clone();
        let (resp, error) = route(path, &body);
        assert!(resp.starts_with("HTTP/1.1 400"), "{path}: {resp}");
        assert_eq!(error["code"], "invalid_input", "{path}");
        assert_eq!(error["range"], range, "{path}");
        let refused = &tool(name, arguments)["_meta"]["quire_error"];
        assert_eq!(refused["message"], error["error"], "{path}");
        for key in ["code", "reason", "range"] {
            assert_eq!(refused[key], error[key], "{path}");
        }
        assert!(book() == before, "{path}");
    }

    // The part and not its chapters, in one undo step each.
    for (path, mut body) in [
        ("/api/replace-text", edit),
        ("/api/smart-typography", clean),
    ] {
        body["scope_node_ids"] = json!([1]);
        body["dry_run"] = json!(false);
        body["options"]["own_only"] = json!(true);
        body["options"].as_object_mut().unwrap().remove("skip");
        if path == "/api/replace-text" {
            body["replace"] = json!("'");
        }
        let version = srv.lock().unwrap().session.state_version();
        body["expected_state_version"] = json!(version);
        let (resp, applied) = route(path, &body);
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{path}: {resp}");
        let nodes = applied["by_node"].as_array().unwrap();
        assert_eq!(
            (nodes.len(), &nodes[0]["node_id"]),
            (1, &json!(1)),
            "{path}"
        );
        assert!(applied["state_version"].as_u64() > Some(version), "{path}");
        let (resp, error) = route(path, &body);
        assert!(resp.starts_with("HTTP/1.1 400"), "{path}: {resp}");
        assert_eq!(error["code"], "stale_preview");
        assert_eq!(tool("undo", json!({}))["isError"], json!(false), "{path}");
    }
    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn upload_rejects_a_missing_or_unknown_session_before_reading_the_body() {
    let (tmp_root, host) = temp_host("upload-precheck");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // Each request declares a 50 MiB body and sends none of it. A server that buffered the
    // body before checking the session would sit in its 30 s body read and answer 408.
    let started = Instant::now();
    let no_sid = send_raw_http(
        &state,
        "POST /api/upload?filename=big.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 52428800\r\n\r\n",
    );
    assert!(no_sid.starts_with("HTTP/1.1 400 Bad Request"), "{no_sid}");
    assert!(no_sid.contains("missing Mcp-Session-Id header"), "{no_sid}");

    let unknown_sid = send_raw_http(
        &state,
        "POST /api/upload?filename=big.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-missing\r\nContent-Length: 52428800\r\n\r\n",
    );
    assert!(
        unknown_sid.starts_with("HTTP/1.1 404 Not Found"),
        "{unknown_sid}"
    );
    assert!(
        unknown_sid.contains("unknown or expired Mcp-Session-Id"),
        "{unknown_sid}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the session check must not wait for body bytes (took {:?})",
        started.elapsed()
    );

    // The size cap still answers first for a body no session could send.
    let too_big_len = crate::files::MAX_FILE_BYTES + 1;
    let oversized = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=big.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: {too_big_len}\r\n\r\n"
        ),
    );
    assert!(
        oversized.starts_with("HTTP/1.1 413 Payload Too Large"),
        "{oversized}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn get_session_expires_idle_sessions_past_their_ttl() {
    let (tmp_root, host) = temp_host("session-ttl");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let t0 = Instant::now();
    let minutes = |m: u64| Duration::from_secs(m * 60);

    // An empty session lives 15 idle minutes. Each lookup restarts the clock.
    let (empty_sid, _) = state.create_session_at(t0).unwrap();
    let (token, stored) = state
        .files
        .put(&empty_sid, "a.bin", "application/octet-stream", b"x")
        .unwrap();
    assert!(state.get_session_at(&empty_sid, t0 + minutes(14)).is_some());
    assert!(state.get_session_at(&empty_sid, t0 + minutes(28)).is_some());
    assert!(
        state.get_session_at(&empty_sid, t0 + minutes(43)).is_none(),
        "15 idle minutes must expire an empty session on lookup"
    );
    assert_eq!(state.session_count(), 0, "the expired entry is removed");
    assert!(state.files.get_for_session(&token, &empty_sid).is_none());
    assert!(!stored.path.exists(), "expiry revokes the session's tokens");
    let after_expiry = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=x HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {empty_sid}\r\n\r\n"
        ),
    );
    assert!(
        after_expiry.starts_with("HTTP/1.1 404 Not Found"),
        "{after_expiry}"
    );

    // A session with a loaded project lives 8 idle hours.
    let (loaded_sid, loaded_srv) = state.create_session_at(t0).unwrap();
    loaded_srv
        .lock()
        .unwrap()
        .session
        .load_project_archive(&one_chapter_archive())
        .unwrap();
    assert!(
        state
            .get_session_at(&loaded_sid, t0 + minutes(16))
            .is_some()
    );
    let last_use = t0 + minutes(16) + minutes(8 * 60) - Duration::from_secs(1);
    assert!(state.get_session_at(&loaded_sid, last_use).is_some());
    assert!(
        state
            .get_session_at(&loaded_sid, last_use + minutes(8 * 60))
            .is_none(),
        "8 idle hours must expire a loaded session on lookup"
    );

    // A session whose lock a running call holds does not expire under that call.
    let (busy_sid, busy_srv) = state.create_session_at(t0).unwrap();
    let running_call = busy_srv.lock().unwrap();
    assert!(state.get_session_at(&busy_sid, t0 + minutes(60)).is_some());
    drop(running_call);
    assert!(
        state
            .get_session_at(&busy_sid, t0 + minutes(60) + minutes(15))
            .is_none()
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

fn send_raw_http_bytes(state: &Arc<HttpAppState>, raw_req: &[u8]) -> Vec<u8> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client.write_all(raw_req).unwrap();
    client.flush().unwrap();
    let _ = client.shutdown(std::net::Shutdown::Write);
    let mut resp = Vec::new();
    client.read_to_end(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
}

#[test]
fn asset_previews_check_book_and_library_rasters_without_blocking_original_downloads() {
    use base64::Engine;

    // One pixel on a 9000 x 9000 GIF canvas. A preview would allocate the full canvas.
    let large = base64::engine::general_purpose::STANDARD
        .decode("R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        .unwrap();
    let small = br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"/>"#;
    let (tmp_root, host) = temp_host("asset-preview");
    let pages = tmp_root.join("assets/pages");
    fs::create_dir_all(&pages).unwrap();
    fs::write(pages.join("book.svg"), small).unwrap();
    fs::write(pages.join("library.svg"), &large).unwrap();
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let (sid, srv) = state.create_session().unwrap();
    let mut assets = AssetStore::default();
    assets.insert("book", "image/gif", large.clone());
    assets.insert("small", "image/svg+xml", small.to_vec());
    srv.lock()
        .unwrap()
        .session
        .load_project_archive(&one_chapter_archive_with_assets(assets))
        .unwrap();

    let fetch = |method: &str, query: &str| {
        let req = format!(
            "{method} /api/asset?id={query} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        );
        send_raw_http_bytes(&state, req.as_bytes())
    };
    assert!(fetch("GET", "small&preview=1").ends_with(small));
    for query in ["book", "library&category=pages"] {
        for method in ["GET", "HEAD"] {
            let preview = fetch(method, &format!("{query}&preview=1"));
            assert!(preview.starts_with(b"HTTP/1.1 204 No Content\r\n"));
            assert!(preview.ends_with(b"\r\n\r\n"));
        }
        let download = fetch("GET", query);
        assert!(download.starts_with(b"HTTP/1.1 200 OK\r\n"));
        assert!(download.ends_with(&large));
    }
    let _ = fs::remove_dir_all(tmp_root);
}

fn build_test_epub_with_crlf_mime() -> Vec<u8> {
    let png_bytes: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    let container_xml = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf = br#"<?xml version="1.0"?>
<package version="3.0" xmlns="http://www.idpf.org/2007/opf" xmlns:dc="http://purl.org/dc/elements/1.1/">
  <metadata><dc:title>CRLF MIME Book</dc:title></metadata>
  <manifest>
    <item id="c1" href="ch1.xhtml" media-type="application/xhtml+xml"/>
    <item id="i1" href="images/fig.png" media-type="image/png&#13;&#10;X-Injected: yes&#13;&#10;Set-Cookie: pwn=1"/>
  </manifest>
  <spine><itemref idref="c1"/></spine>
</package>"#;
    let ch1 = br#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>Ch 1</title></head><body><p><img src="images/fig.png" alt="Fig"/></p><p>Body text.</p></body></html>"#;
    crate::assets::tests::build_stored_zip(&[
        ("mimetype", b"application/epub+zip"),
        ("META-INF/container.xml", container_xml),
        ("OEBPS/content.opf", opf),
        ("OEBPS/ch1.xhtml", ch1),
        ("OEBPS/images/fig.png", png_bytes),
    ])
}

#[test]
fn epub_crlf_mime_injection_is_sanitized_end_to_end_over_http() {
    let (tmp_root, host) = temp_host("crlf-epub");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let (sid, _) = state.create_session().unwrap();
    let epub = build_test_epub_with_crlf_mime();
    let mut upload_req = format!(
        "POST /api/upload?filename=crlf.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n",
        epub.len()
    )
    .into_bytes();
    upload_req.extend_from_slice(&epub);
    let upload_raw = String::from_utf8(send_raw_http_bytes(&state, &upload_req)).unwrap();
    assert!(upload_raw.starts_with("HTTP/1.1 200 OK"), "{upload_raw}");
    let upload_json: serde_json::Value =
        serde_json::from_str(upload_raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let upload_id = upload_json["upload_id"].as_str().unwrap();

    let import_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "import_source",
            "arguments": { "upload_id": upload_id }
        }
    })
    .to_string();
    let import_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{import_body}",
            import_body.len()
        ),
    );
    assert!(import_resp.starts_with("HTTP/1.1 200 OK"), "{import_resp}");
    assert!(import_resp.contains("\"isError\":false"), "{import_resp}");

    // `inspect_images` reports a clean `image/png` MIME without any injected CR/LF headers.
    let inspect_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "inspect_images", "arguments": {} }
    })
    .to_string();
    let inspect_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{inspect_body}",
            inspect_body.len()
        ),
    );
    assert!(
        inspect_resp.starts_with("HTTP/1.1 200 OK"),
        "{inspect_resp}"
    );
    let inspect_rpc: serde_json::Value =
        serde_json::from_str(inspect_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let images: serde_json::Value = serde_json::from_str(
        inspect_rpc["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let first_img = &images[0];
    assert_eq!(first_img["mime"], "image/png", "{images}");
    let asset_id = first_img["asset_id"].as_str().unwrap();

    // `GET /api/asset` emits a clean `Content-Type: image/png` and NO injected headers.
    let asset_req = format!(
        "GET /api/asset?id={asset_id} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
    );
    let asset_bytes = send_raw_http_bytes(&state, asset_req.as_bytes());
    let header_end = asset_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("HTTP header separator");
    let headers_str = std::str::from_utf8(&asset_bytes[..header_end]).unwrap();
    assert!(
        headers_str.starts_with("HTTP/1.1 200 OK\r\n"),
        "{headers_str}"
    );
    assert!(
        headers_str.contains("\r\nContent-Type: image/png\r\n")
            || headers_str.ends_with("\r\nContent-Type: image/png"),
        "expected clean Content-Type: image/png, got:\n{headers_str}"
    );
    assert!(
        !headers_str.to_ascii_lowercase().contains("x-injected"),
        "X-Injected header must never appear:\n{headers_str}"
    );
    assert!(
        !headers_str.to_ascii_lowercase().contains("set-cookie"),
        "Set-Cookie header must never appear:\n{headers_str}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_mcp_tool_panic_evicts_session_revokes_tokens_and_returns_structured_error() {
    let (tmp_root, host) = temp_host("mcp-panic-evict");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let (sid, srv) = state.create_session().unwrap();
    srv.lock()
        .unwrap()
        .session
        .load_project_archive(&one_chapter_archive())
        .unwrap();
    let (tok, stored) = state
        .files
        .put(&sid, "artifact.pdf", "application/pdf", b"%PDF-1.4")
        .unwrap();
    assert!(stored.path.exists());

    // Invoking a panicking tool over HTTP POST /mcp must unwind into the session wrapper,
    // poison + evict the session, revoke its tokens, and answer with JSON-RPC -32603 carrying
    // both `error.data.quire_error` and `_meta.quire_error` while preserving request `id`.
    let panic_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 77,
        "method": "tools/call",
        "params": { "name": "__test_panic", "arguments": {} }
    })
    .to_string();
    let resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{panic_body}",
            panic_body.len()
        ),
    );
    assert!(
        resp.starts_with("HTTP/1.1 500 Internal Server Error"),
        "{resp}"
    );
    assert!(
        !resp.contains("Mcp-Session-Id:"),
        "evicted session id must not be echoed: {resp}"
    );
    let rpc: serde_json::Value =
        serde_json::from_str(resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(rpc["jsonrpc"], "2.0");
    assert_eq!(rpc["id"], 77);
    assert_eq!(rpc["error"]["code"], -32603);
    assert_eq!(rpc["_meta"]["quire_error"]["code"], "internal");
    assert_eq!(rpc["error"]["data"]["quire_error"]["code"], "internal");
    assert_eq!(
        rpc["_meta"]["quire_error"]["message"],
        rpc["error"]["message"]
    );
    assert!(
        rpc["error"]["message"]
            .as_str()
            .unwrap()
            .contains("simulated tool panic"),
        "{rpc}"
    );

    // Session is gone from SessionTable, lock is poisoned, and tokens are revoked on disk.
    assert!(state.get_session(&sid).is_none());
    assert!(srv.lock().is_err(), "panic must poison the session mutex");
    assert!(state.files.get_for_session(&tok, &sid).is_none());
    assert!(!stored.path.exists());

    // Subsequent request with the evicted Mcp-Session-Id returns 404 Not Found.
    let follow_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 78,
        "method": "tools/call",
        "params": { "name": "inspect_structure", "arguments": {} }
    })
    .to_string();
    let follow_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{follow_body}",
            follow_body.len()
        ),
    );
    assert!(
        follow_resp.starts_with("HTTP/1.1 404 Not Found"),
        "evicted session must fail with 404 on reuse: {follow_resp}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn loopback_host_header_validation_rejects_non_loopback_and_wrong_ports() {
    let (tmp_root, host) = temp_host("host-header");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );

    // Reject public domains, LAN IPs, missing ports on non-80 servers, and wrong ports.
    for bad_host in [
        "attacker.example:7420",
        "evil.com:7420",
        "192.168.1.10:7420",
        "10.0.0.5:7420",
        "studio.local:7420",
        "127.0.0.1",
        "127.0.0.1:8080",
        "localhost:8080",
        "[::1]:8080",
        "[2001:db8::1]:7420",
        "[evil]:7420",
    ] {
        let resp = send_raw_http(
            &state,
            &format!("GET /health HTTP/1.1\r\nHost: {bad_host}\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for Host={bad_host}, got: {resp}"
        );
    }

    // Accept loopback hosts on the exact listening port.
    for good_host in [
        "127.0.0.1:7420",
        "localhost:7420",
        "[::1]:7420",
        "[::ffff:127.0.0.1]:7420",
    ] {
        let resp = send_raw_http(
            &state,
            &format!("GET /health HTTP/1.1\r\nHost: {good_host}\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "expected 200 for Host={good_host}, got: {resp}"
        );
    }

    // When listening on port 80, portless loopback hosts are accepted while non-loopback stays 403.
    let mut port80_ep = test_endpoints();
    port80_ep.port = 80;
    let port80_state = Arc::new(
        HttpAppState::new(port80_ep, false, Arc::new(AtomicBool::new(false)), host).unwrap(),
    );
    let ok_p80 = send_raw_http(
        &port80_state,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    );
    assert!(ok_p80.starts_with("HTTP/1.1 200 OK"), "{ok_p80}");
    let bad_p80 = send_raw_http(
        &port80_state,
        "GET /health HTTP/1.1\r\nHost: 192.168.1.10\r\n\r\n",
    );
    assert!(bad_p80.starts_with("HTTP/1.1 403 Forbidden"), "{bad_p80}");

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn api_close_closes_project_revokes_tokens_and_resets_session_to_idle_ttl() {
    let (tmp_root, host) = temp_host("api-close");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // Missing or unknown session id returns 400 / 404.
    let no_sid = send_raw_http(
        &state,
        "POST /api/close HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(no_sid.starts_with("HTTP/1.1 400 Bad Request"), "{no_sid}");
    let bad_sid = send_raw_http(
        &state,
        "POST /api/close HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-missing\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(bad_sid.starts_with("HTTP/1.1 404 Not Found"), "{bad_sid}");

    // Create a session, upload and import an EPUB, and generate a download token.
    let (sid, _) = state.create_session().unwrap();
    let epub = build_test_epub_with_crlf_mime();
    let mut upload_req = format!(
        "POST /api/upload?filename=close.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n",
        epub.len()
    )
    .into_bytes();
    upload_req.extend_from_slice(&epub);
    let upload_raw = String::from_utf8(send_raw_http_bytes(&state, &upload_req)).unwrap();
    assert!(upload_raw.starts_with("HTTP/1.1 200 OK"), "{upload_raw}");
    let upload_json: serde_json::Value =
        serde_json::from_str(upload_raw.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let upload_id = upload_json["upload_id"].as_str().unwrap().to_string();

    let import_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": "import_source", "arguments": { "upload_id": upload_id } }
    })
    .to_string();
    let import_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{import_body}",
            import_body.len()
        ),
    );
    assert!(import_resp.starts_with("HTTP/1.1 200 OK"), "{import_resp}");
    assert!(import_resp.contains("\"isError\":false"), "{import_resp}");

    let cal_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": { "name": "generate_calibration_sheet", "arguments": {} }
    })
    .to_string();
    let cal_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{cal_body}",
            cal_body.len()
        ),
    );
    assert!(cal_resp.starts_with("HTTP/1.1 200 OK"), "{cal_resp}");
    let cal_rpc: serde_json::Value =
        serde_json::from_str(cal_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let cal_payload: serde_json::Value =
        serde_json::from_str(cal_rpc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let dl_tok = cal_payload["download_url"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let dl_path = state
        .files
        .get_for_session(&dl_tok, &sid)
        .expect("download token live before close")
        .path;

    // While loaded, session uses the 8-hour TTL (survives 16 idle minutes).
    let before_close = Instant::now();
    assert!(
        state
            .get_session_at(&sid, before_close + Duration::from_secs(16 * 60))
            .is_some(),
        "loaded session must survive past the 15-minute empty TTL"
    );

    // POST /api/close succeeds cleanly (also without Content-Length when empty).
    let close_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/close HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(close_resp.starts_with("HTTP/1.1 200 OK"), "{close_resp}");
    assert!(close_resp.contains("\"closed\":true"), "{close_resp}");

    // Subsequent inspect_structure fails with `no_project`.
    let struct_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": { "name": "inspect_structure", "arguments": {} }
    })
    .to_string();
    let struct_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{struct_body}",
            struct_body.len()
        ),
    );
    assert!(struct_resp.starts_with("HTTP/1.1 200 OK"), "{struct_resp}");
    let struct_rpc: serde_json::Value =
        serde_json::from_str(struct_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(struct_rpc["result"]["isError"], true);
    assert_eq!(
        struct_rpc["result"]["_meta"]["quire_error"]["code"],
        "no_project"
    );

    // Prior download token returns 404 and its file was removed from disk.
    let dl_after = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{dl_tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(
        dl_after.starts_with("HTTP/1.1 404 Not Found"),
        "revoked download token must return 404: {dl_after}"
    );
    assert!(!dl_path.exists());

    // Session is now idle/empty, so it drops back from the 8-hour loaded TTL to the 15-minute TTL.
    let after_close = Instant::now();
    assert!(
        state
            .get_session_at(&sid, after_close + Duration::from_secs(16 * 60))
            .is_none(),
        "closed session must revert to empty 15-minute idle TTL"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http10_requires_host_header_on_api_and_mcp_routes() {
    let (tmp_root, host) = temp_host("http10-host");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // Health probes over HTTP/1.0 without Host still work.
    let health = send_raw_http(&state, "GET /health HTTP/1.0\r\n\r\n");
    assert!(health.starts_with("HTTP/1.1 200 OK"), "{health}");

    // HTTP/1.0 `/api/*` and `/mcp` without Host must be rejected with 400.
    let api_info = send_raw_http(&state, "GET /api/info HTTP/1.0\r\n\r\n");
    assert!(
        api_info.starts_with("HTTP/1.1 400 Bad Request"),
        "{api_info}"
    );
    assert!(api_info.contains("missing Host header"), "{api_info}");

    let mcp_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let mcp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.0\r\nContent-Length: {}\r\n\r\n{mcp_body}",
            mcp_body.len()
        ),
    );
    assert!(mcp.starts_with("HTTP/1.1 400 Bad Request"), "{mcp}");
    assert!(mcp.contains("missing Host header"), "{mcp}");

    // With a valid Host header, HTTP/1.0 `/api/info` succeeds.
    let api_ok = send_raw_http(
        &state,
        "GET /api/info HTTP/1.0\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(api_ok.starts_with("HTTP/1.1 200 OK"), "{api_ok}");

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn theme_css_read_distinguishes_oversize_413_from_io_error_500() {
    let (tmp_root, host) = temp_host("theme-css-io");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );
    let theme_path = host.theme_css().path().to_path_buf();
    fs::create_dir_all(theme_path.parent().unwrap()).unwrap();

    // Oversized theme.css -> 413 Payload Too Large with structured code.
    fs::write(
        &theme_path,
        vec![b' '; crate::assets::MAX_CUSTOM_THEME_CSS_BYTES + 1],
    )
    .unwrap();
    let too_big = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        too_big.starts_with("HTTP/1.1 413 Payload Too Large"),
        "{too_big}"
    );
    assert!(
        too_big.contains("\"code\":\"payload_too_large\""),
        "{too_big}"
    );

    // Unreadable theme.css (I/O failure) -> 500 Internal Server Error, not 413.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(&theme_path, b":root { --q-accent: #123456; }").unwrap();
        let prev = fs::metadata(&theme_path).unwrap().permissions();
        let mut no_read = prev.clone();
        no_read.set_mode(0o000);
        if fs::set_permissions(&theme_path, no_read).is_ok() {
            // Skip assertion only if running as root (CAP_DAC_OVERRIDE ignores 0o000).
            if fs::read(&theme_path).is_err() {
                let io_err = send_raw_http(
                    &state,
                    "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
                );
                assert!(
                    io_err.starts_with("HTTP/1.1 500 Internal Server Error"),
                    "I/O failure must map to 500, not 413: {io_err}"
                );
                assert!(io_err.contains("\"code\":\"io_error\""), "{io_err}");
            }
            let _ = fs::set_permissions(&theme_path, prev);
        }
    }

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn body_memory_budget_bounds_concurrent_bodies_and_upload_errors_carry_structured_codes() {
    let (tmp_root, host) = temp_host("body-budget-and-upload");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let (sid, _) = state.create_session().unwrap();

    // Streaming upload stores exact bytes on disk and leaves body memory budget at 0.
    let payload = b"hello streamed upload bytes 0123456789";
    let ok = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=note.bin HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{}",
            payload.len(),
            std::str::from_utf8(payload).unwrap()
        ),
    );
    assert!(ok.starts_with("HTTP/1.1 200 OK"), "{ok}");
    assert_eq!(state.body_budget.in_use_bytes(), 0);
    let ok_json: serde_json::Value =
        serde_json::from_str(ok.split_once("\r\n\r\n").unwrap().1).unwrap();
    let upload_id = ok_json["upload_id"].as_str().unwrap();
    let downloaded = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{upload_id} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(downloaded.starts_with("HTTP/1.1 200 OK"), "{downloaded}");
    assert_eq!(
        downloaded.split_once("\r\n\r\n").unwrap().1.as_bytes(),
        payload
    );

    // Structured codes on upload errors: empty body, missing session, unknown session, oversized.
    let empty = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=empty.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: 0\r\n\r\n"
        ),
    );
    assert!(empty.starts_with("HTTP/1.1 400 Bad Request"), "{empty}");
    assert!(empty.contains("\"code\":\"invalid_input\""), "{empty}");

    let missing_sid = send_raw_http(
        &state,
        "POST /api/upload?filename=a.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 4\r\n\r\nabcd",
    );
    assert!(
        missing_sid.contains("\"code\":\"invalid_input\""),
        "{missing_sid}"
    );

    let bad_sid = send_raw_http(
        &state,
        "POST /api/upload?filename=a.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-nope\r\nContent-Length: 4\r\n\r\nabcd",
    );
    assert!(
        bad_sid.contains("\"code\":\"session_expired\""),
        "{bad_sid}"
    );

    let too_big_len = crate::files::MAX_FILE_BYTES + 1;
    let oversized = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=a.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: {too_big_len}\r\n\r\n"
        ),
    );
    assert!(
        oversized.starts_with("HTTP/1.1 413 Payload Too Large"),
        "{oversized}"
    );
    assert!(
        oversized.contains("\"code\":\"payload_too_large\""),
        "{oversized}"
    );

    // Sessionless POST /mcp is capped at 64 KiB before reading any body bytes.
    let huge_sessionless_len = super::parser::MAX_SESSIONLESS_MCP_BODY_BYTES + 1;
    let sessionless_too_big = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {huge_sessionless_len}\r\n\r\n"
        ),
    );
    assert!(
        sessionless_too_big.starts_with("HTTP/1.1 413 Payload Too Large"),
        "sessionless /mcp > 64 KiB must be rejected: {sessionless_too_big}"
    );
    assert!(
        sessionless_too_big.contains("\"code\":\"payload_too_large\""),
        "{sessionless_too_big}"
    );

    // Exhausting the body memory budget returns 503 `server_busy` and recovers cleanly on release.
    assert!(
        state
            .body_budget
            .try_reserve(super::parser::MAX_INFLIGHT_BODY_BYTES)
    );
    let mcp_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let busy = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{mcp_body}",
            mcp_body.len()
        ),
    );
    state
        .body_budget
        .release(super::parser::MAX_INFLIGHT_BODY_BYTES);
    assert!(
        busy.starts_with("HTTP/1.1 503 Service Unavailable"),
        "{busy}"
    );
    assert!(busy.contains("\"code\":\"server_busy\""), "{busy}");
    let recovered = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{mcp_body}",
            mcp_body.len()
        ),
    );
    assert!(recovered.starts_with("HTTP/1.1 200 OK"), "{recovered}");
    assert_eq!(state.body_budget.in_use_bytes(), 0);

    // If a session is evicted mid-upload, handle_upload returns 404 session_expired and cleans
    // up the temporary file on disk instead of leaving an orphan.
    let (evicted_sid, _) = state.create_session().unwrap();
    let files_before: usize = fs::read_dir(state.files.root_dir()).unwrap().count();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state_bg = Arc::clone(&state);
    let server_thread = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let _ = handle_connection(stream, &state_bg);
    });
    let mut client_sock = TcpStream::connect(addr).unwrap();
    client_sock
        .write_all(
            format!(
                "POST /api/upload?filename=race.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {evicted_sid}\r\nContent-Length: 10\r\n\r\n12345"
            )
            .as_bytes(),
        )
        .unwrap();
    // Wait deterministically until handle_upload passes require_session and reserves its
    // 10-byte in-flight disk slot, proving eviction happens mid-stream rather than pre-stream.
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.files.inflight_bytes() < 10 {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for handle_upload to enter put_from_writer"
        );
        std::thread::yield_now();
    }
    assert!(state.delete_session(Some(&evicted_sid)));
    client_sock.write_all(b"67890").unwrap();
    client_sock.shutdown(std::net::Shutdown::Write).unwrap();
    let mut evicted_resp = String::new();
    client_sock.read_to_string(&mut evicted_resp).unwrap();
    server_thread.join().unwrap();
    assert!(
        evicted_resp.starts_with("HTTP/1.1 404 Not Found"),
        "mid-stream session eviction must return 404: {evicted_resp}"
    );
    assert!(
        evicted_resp.contains("\"code\":\"session_expired\""),
        "{evicted_resp}"
    );
    assert_eq!(state.files.inflight_bytes(), 0);
    let files_after: usize = fs::read_dir(state.files.root_dir()).unwrap().count();
    assert_eq!(
        files_after, files_before,
        "evicted mid-stream upload must leave zero orphaned temp files"
    );

    // An expired/unknown Mcp-Session-Id on a >64 KiB POST /mcp returns 404 session_expired
    // (so Studio clients auto-recover) before reading any body bytes, whereas a sessionless
    // >64 KiB POST /mcp returns 413 payload_too_large.
    let expired_large_mcp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: expired-session-id\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            super::parser::MAX_SESSIONLESS_MCP_BODY_BYTES + 1024
        ),
    );
    assert!(
        expired_large_mcp.starts_with("HTTP/1.1 404 Not Found"),
        "expired session >64 KiB POST /mcp must return 404 session_expired: {expired_large_mcp}"
    );
    assert!(
        expired_large_mcp.contains("\"code\":\"session_expired\""),
        "{expired_large_mcp}"
    );

    // `/api/impose/preview` names the offending field on JSON type errors.
    let mut bad_spec = serde_json::to_value(quire_core::impose::ImpositionSpec::default()).unwrap();
    bad_spec["creep_mode"] = serde_json::json!(123);
    let bad_preview_body = serde_json::json!({ "spec": bad_spec, "query": {} }).to_string();
    let bad_preview = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_preview_body}",
            bad_preview_body.len()
        ),
    );
    assert!(
        bad_preview.starts_with("HTTP/1.1 400 Bad Request"),
        "{bad_preview}"
    );
    assert!(bad_preview.contains("spec.creep_mode"), "{bad_preview}");

    // Router returns 503 session_limit when all MAX_SESSIONS slots hold loaded projects.
    let cap_state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&state.host),
        )
        .unwrap(),
    );
    let tiny_archive = export_project_archive(&Project::from_work(Work {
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
    for _ in 0..MAX_SESSIONS {
        let (_sid, srv) = cap_state.create_session().unwrap();
        srv.lock()
            .unwrap()
            .session
            .load_project_archive(&tiny_archive)
            .unwrap();
    }
    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let at_cap = send_raw_http(
        &cap_state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}",
            init_body.len()
        ),
    );
    assert!(
        at_cap.starts_with("HTTP/1.1 503 Service Unavailable"),
        "router must return 503 at session cap: {at_cap}"
    );
    assert!(at_cap.contains("\"code\":\"session_limit\""), "{at_cap}");

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_header_line_trickle_deadline_error_codes_and_midcall_delete_revocation() {
    use std::io::{BufReader, Read as _, Write as _};
    use std::net::{TcpListener, TcpStream};

    // 1. Trickling 1 byte every 120 ms inside a single unfinished request line must trip
    //    `header_deadline` (400 ms) rather than resetting SO_RCVTIMEO on each byte.
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap();
    let trickle = std::thread::spawn(move || {
        let mut client = TcpStream::connect(addr).expect("connect");
        for &b in b"GET /health?aaaaaaaaaaaaaaaa HTTP/1.1\r\n" {
            if client.write_all(&[b]).is_err() {
                break;
            }
            let _ = client.flush();
            std::thread::sleep(Duration::from_millis(120));
        }
    });
    let (server_stream, _) = listener.accept().expect("accept");
    let mut reader = BufReader::new(server_stream);
    let started = Instant::now();
    let res =
        super::parser::read_request_head(&mut reader, Instant::now() + Duration::from_millis(350));
    let elapsed = started.elapsed();
    assert!(
        matches!(res, Err(super::parser::HeadParseError::Timeout)),
        "expected HeadParseError::Timeout for trickling header line"
    );
    assert!(
        elapsed < Duration::from_secs(2),
        "single-line trickle must enforce aggregate header deadline, took {elapsed:?}"
    );
    drop(reader);
    let _ = trickle.join();

    // 2. All HTTP JSON error responses populate stable `"code"`, and unknown sessions
    //    consistently return `404` + `"code":"session_expired"` across /mcp and /api/*.
    let (tmp_root, host) = temp_host("p5-http");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let ping = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let cases = [
        (
            "POST /mcp unknown sid",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nMcp-Session-Id: quire-0000\r\nContent-Length: {}\r\n\r\n{ping}",
                ping.len()
            ),
            "404 Not Found",
            "session_expired",
        ),
        (
            "POST /mcp missing sid",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ping}",
                ping.len()
            ),
            "400 Bad Request",
            "invalid_input",
        ),
        (
            "POST /mcp bad sid chars",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nMcp-Session-Id: a.b\r\nContent-Length: {}\r\n\r\n{ping}",
                ping.len()
            ),
            "400 Bad Request",
            "invalid_input",
        ),
        (
            "POST /mcp evil Origin",
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nOrigin: http://evil.example\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{ping}",
                ping.len()
            ),
            "403 Forbidden",
            "forbidden",
        ),
        (
            "GET /api/asset unknown sid",
            "GET /api/asset?id=x HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-0000\r\n\r\n"
                .to_string(),
            "404 Not Found",
            "session_expired",
        ),
        (
            "GET /api/asset missing sid",
            "GET /api/asset?id=x HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n".to_string(),
            "400 Bad Request",
            "invalid_input",
        ),
        (
            "POST /api/upload unknown sid",
            "POST /api/upload?filename=a.md HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: quire-0000\r\nContent-Length: 1\r\n\r\nx"
                .to_string(),
            "404 Not Found",
            "session_expired",
        ),
    ];
    for (label, raw_req, expected_status, expected_code) in cases {
        let resp = send_raw_http(&state, &raw_req);
        assert!(
            resp.starts_with(&format!("HTTP/1.1 {expected_status}")),
            "{label}: expected {expected_status}, got {resp}"
        );
        let (_, body) = resp.split_once("\r\n\r\n").expect("http body");
        let json: serde_json::Value = serde_json::from_str(body).expect("json error body");
        assert_eq!(
            json.get("code").and_then(|v| v.as_str()),
            Some(expected_code),
            "{label}: expected code={expected_code}, got {body}"
        );
    }

    // 3. DELETE /mcp while an MCP tool call is executing under the session lock revokes
    //    any files stored by that call and returns 404 `session_expired` instead of 200 OK.
    let (sid, srv) = state.create_session().expect("create session");
    {
        let mut guard = srv.lock().unwrap();
        guard
            .session
            .import_source(&quire_core::importer::MarkdownImporter, b"# One\n\nText.\n")
            .expect("import md");
    }
    let tool_body = r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"export_manuscript","arguments":{"format":"markdown"}}}"#;
    let raw_tool_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{tool_body}",
        tool_body.len()
    );
    // Hold the session mutex while sending POST /mcp so we deterministically invoke DELETE /mcp
    // after handle_mcp_post looks up the session and before lock_session_isolated finishes.
    let held_guard = srv.lock().unwrap();
    let srv_listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let srv_addr = srv_listener.local_addr().unwrap();
    let state_bg = Arc::clone(&state);
    let server_thread = std::thread::spawn(move || {
        let (sock, _) = srv_listener.accept().unwrap();
        let _ = super::router::handle_connection(sock, &state_bg);
    });
    let mut client = TcpStream::connect(srv_addr).unwrap();
    client.write_all(raw_tool_req.as_bytes()).unwrap();
    client.flush().unwrap();
    let _ = client.shutdown(std::net::Shutdown::Write);
    // Wait briefly for handler thread to pass get_session() and block on the session mutex,
    // then remove the session from the table (simulating concurrent DELETE /mcp) and release lock.
    std::thread::sleep(Duration::from_millis(80));
    assert!(state.delete_session(Some(&sid)));
    drop(held_guard);
    let mut resp_buf = String::new();
    let _ = client.read_to_string(&mut resp_buf);
    server_thread.join().unwrap();

    assert!(
        resp_buf.starts_with("HTTP/1.1 404 Not Found"),
        "tool call whose session was deleted mid-flight must return 404, got: {resp_buf}"
    );
    assert!(
        resp_buf.contains("\"code\":\"session_expired\""),
        "expected session_expired code, got: {resp_buf}"
    );
    let stored = fs::read_dir(state.files.root_dir())
        .unwrap()
        .filter(|entry| {
            !entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with('.')
        })
        .count();
    assert_eq!(
        stored, 0,
        "files stored during a deleted-mid-call tool invocation must be revoked immediately"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_sec_fetch_site_strict_impose_preview_and_rfc5987_downloads() {
    let (tmp_root, host) = temp_host("r2-http");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // 1. Reject Sec-Fetch-Site: cross-site and same-site on /api/* even without Origin.
    let css = ":root{--secret-token:\"private\"}";
    let put_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: {}\r\n\r\n{css}",
            css.len()
        ),
    );
    assert!(put_resp.starts_with("HTTP/1.1 200 OK"), "{put_resp}");

    for bad_site in ["cross-site", "same-site", "CROSS-SITE"] {
        let resp = send_raw_http(
            &state,
            &format!(
                "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nSec-Fetch-Site: {bad_site}\r\nSec-Fetch-Mode: no-cors\r\nSec-Fetch-Dest: style\r\n\r\n"
            ),
        );
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "Sec-Fetch-Site: {bad_site} must be rejected with 403, got: {resp}"
        );
        assert!(!resp.contains("secret-token"), "must not leak theme CSS");
    }
    for ok_site in ["same-origin", "none"] {
        let resp = send_raw_http(
            &state,
            &format!(
                "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nSec-Fetch-Site: {ok_site}\r\n\r\n"
            ),
        );
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "Sec-Fetch-Site: {ok_site} must be allowed, got: {resp}"
        );
    }

    // 2. POST /api/impose/preview rejects unknown keys inside `spec` and `spec.sewing_marks`.
    let mut spec_val = serde_json::to_value(ImpositionSpec::default()).unwrap();
    spec_val
        .as_object_mut()
        .unwrap()
        .insert("creep_mmm".into(), serde_json::json!(5.0));
    let typo_body = serde_json::json!({
        "spec": spec_val,
        "query": { "logical_pages": 32 }
    })
    .to_string();
    let typo_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{typo_body}",
            typo_body.len()
        ),
    );
    assert!(
        typo_resp.starts_with("HTTP/1.1 400 Bad Request"),
        "misspelled spec field must return 400, got: {typo_resp}"
    );
    assert!(
        typo_resp.contains("\"code\":\"invalid_input\"") && typo_resp.contains("creep_mmm"),
        "expected invalid_input mentioning creep_mmm, got: {typo_resp}"
    );

    let mut sm_spec = serde_json::to_value(ImpositionSpec::default()).unwrap();
    sm_spec["sewing_marks"]
        .as_object_mut()
        .unwrap()
        .insert("bogus_mark".into(), serde_json::json!(1));
    let sm_body = serde_json::json!({
        "spec": sm_spec,
        "query": { "logical_pages": 32 }
    })
    .to_string();
    let sm_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{sm_body}",
            sm_body.len()
        ),
    );
    assert!(
        sm_resp.starts_with("HTTP/1.1 400 Bad Request") && sm_resp.contains("bogus_mark"),
        "unknown field inside spec.sewing_marks must return 400, got: {sm_resp}"
    );

    // 3. Non-ASCII download filename produces strict-ASCII RFC 5987 Content-Disposition.
    let (sid, _srv) = state.create_session().expect("create session");
    let (tok, _) = state
        .files
        .put(
            &sid,
            "كتاب-التجليد-manuscript.epub",
            "application/epub+zip",
            b"EPUB",
        )
        .expect("store unicode file");
    let dl_resp = send_raw_http(
        &state,
        &format!(
            "GET /api/files/{tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(dl_resp.starts_with("HTTP/1.1 200 OK"), "{dl_resp}");
    let headers_part = dl_resp.split("\r\n\r\n").next().unwrap_or("");
    assert!(
        headers_part.is_ascii(),
        "HTTP response headers must remain strict ASCII: {headers_part}"
    );
    assert!(
        headers_part.contains("filename*=UTF-8''%D9%83%D8%AA%D8%A7%D8%A8"),
        "expected RFC 5987 UTF-8 filename* parameter, got:\n{headers_part}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

fn read_http_headers(reader: &mut std::io::BufReader<TcpStream>) -> (String, usize) {
    use std::io::BufRead as _;

    let mut headers = String::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).unwrap();
        assert!(
            n > 0,
            "unexpected EOF while reading HTTP response headers: {headers:?}"
        );
        headers.push_str(&line);
        if line == "\r\n" {
            break;
        }
    }
    let content_length = headers
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().unwrap())
        })
        .expect("Content-Length header");
    (headers, content_length)
}

fn read_http_response(reader: &mut std::io::BufReader<TcpStream>) -> (String, Vec<u8>) {
    let (headers, content_length) = read_http_headers(reader);
    let mut body = vec![0u8; content_length];
    reader.read_exact(&mut body).unwrap();
    (headers, body)
}

fn send_http_without_half_close(state: &Arc<HttpAppState>, raw_req: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    client.write_all(raw_req.as_bytes()).unwrap();
    client.flush().unwrap();
    let mut resp = String::new();
    client.read_to_string(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
}

#[test]
fn http11_keep_alive_reuses_single_tcp_connection_across_routes() {
    let (tmp_root, host) = temp_host("keep-alive-reuse");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(&state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });

    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = std::io::BufReader::new(client.try_clone().unwrap());

    // 1. GET /health
    client
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n")
        .unwrap();
    client.flush().unwrap();
    let (h1, b1) = read_http_response(&mut reader);
    assert!(h1.starts_with("HTTP/1.1 200 OK\r\n"), "{h1}");
    assert!(h1.contains("Connection: keep-alive\r\n"), "{h1}");
    assert!(h1.contains("Keep-Alive: timeout=5, max=100\r\n"), "{h1}");
    let j1: serde_json::Value = serde_json::from_slice(&b1).unwrap();
    assert_eq!(j1["status"], "ok");

    // 2. GET /api/info on the same socket
    client
        .write_all(b"GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n")
        .unwrap();
    client.flush().unwrap();
    let (h2, b2) = read_http_response(&mut reader);
    assert!(h2.starts_with("HTTP/1.1 200 OK\r\n"), "{h2}");
    assert!(h2.contains("Connection: keep-alive\r\n"), "{h2}");
    let j2: serde_json::Value = serde_json::from_slice(&b2).unwrap();
    assert_eq!(j2["name"], "quire");
    assert_eq!(j2["mode"], "local_native");

    // 3. POST /mcp initialize on the same socket
    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    client
        .write_all(
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}",
                init_body.len()
            )
            .as_bytes(),
        )
        .unwrap();
    client.flush().unwrap();
    let (h3, b3) = read_http_response(&mut reader);
    assert!(h3.starts_with("HTTP/1.1 200 OK\r\n"), "{h3}");
    assert!(h3.contains("Connection: keep-alive\r\n"), "{h3}");
    let sid = h3
        .lines()
        .find_map(|line| {
            let (k, v) = line.split_once(':')?;
            k.eq_ignore_ascii_case("mcp-session-id")
                .then(|| v.trim().to_string())
        })
        .expect("Mcp-Session-Id header from initialize");
    let j3: serde_json::Value = serde_json::from_slice(&b3).unwrap();
    assert_eq!(j3["id"], 1);
    assert!(j3["result"].is_object(), "{j3}");

    // 4. Follow-up POST /mcp ping with Connection: close ends the persistent connection cleanly.
    let ping_body = r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#;
    client
        .write_all(
            format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{ping_body}",
                ping_body.len()
            )
            .as_bytes(),
        )
        .unwrap();
    client.flush().unwrap();
    let (h4, b4) = read_http_response(&mut reader);
    assert!(h4.starts_with("HTTP/1.1 200 OK\r\n"), "{h4}");
    assert!(h4.contains("Connection: close\r\n"), "{h4}");
    let j4: serde_json::Value = serde_json::from_slice(&b4).unwrap();
    assert_eq!(j4["id"], 2);

    let mut trailing = Vec::new();
    reader.read_to_end(&mut trailing).unwrap();
    assert!(trailing.is_empty());
    srv_handle.join().unwrap();

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn connection_close_and_http10_default_close_end_connection_immediately() {
    let (tmp_root, host) = temp_host("keep-alive-close");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    // Explicit Connection: close (including multi-token and duplicate headers) closes immediately
    // without requiring the client to half-close its write stream.
    for req in [
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nConnection: close\r\n\r\n",
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nConnection: keep-alive, CLOSE\r\n\r\n",
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nConnection: keep-alive\r\nConnection: close\r\n\r\n",
        "GET /health HTTP/1.0\r\n\r\n",
    ] {
        let resp = send_http_without_half_close(&state, req);
        assert!(resp.starts_with("HTTP/1.1 200 OK\r\n"), "{req:?} -> {resp}");
        assert!(
            resp.contains("Connection: close\r\n"),
            "expected Connection: close for {req:?}, got: {resp}"
        );
        assert!(
            !resp.contains("Connection: keep-alive"),
            "unexpected keep-alive for {req:?}, got: {resp}"
        );
    }

    // HTTP/1.0 with explicit Connection: keep-alive reuses the socket until a default HTTP/1.0 closes it.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(&state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut reader = std::io::BufReader::new(client.try_clone().unwrap());

    client
        .write_all(b"GET /health HTTP/1.0\r\nConnection: keep-alive\r\n\r\n")
        .unwrap();
    client.flush().unwrap();
    let (h1, _) = read_http_response(&mut reader);
    assert!(h1.starts_with("HTTP/1.1 200 OK\r\n"), "{h1}");
    assert!(h1.contains("Connection: keep-alive\r\n"), "{h1}");

    client.write_all(b"GET /health HTTP/1.0\r\n\r\n").unwrap();
    client.flush().unwrap();
    let (h2, _) = read_http_response(&mut reader);
    assert!(h2.starts_with("HTTP/1.1 200 OK\r\n"), "{h2}");
    assert!(h2.contains("Connection: close\r\n"), "{h2}");

    let mut eof_buf = Vec::new();
    reader.read_to_end(&mut eof_buf).unwrap();
    assert!(eof_buf.is_empty());
    srv_handle.join().unwrap();

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn error_responses_and_shutdown_force_connection_close() {
    let (tmp_root, host) = temp_host("keep-alive-errors");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );

    for (expected_status, req) in [
        (
            "404 Not Found",
            "GET /api/does-not-exist HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
        ),
        (
            "403 Forbidden",
            "GET /health HTTP/1.1\r\nHost: evil.example:7420\r\n\r\n",
        ),
        (
            "400 Bad Request",
            "GET /api/asset?id=missing HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
        ),
    ] {
        let resp = send_http_without_half_close(&state, req);
        assert!(
            resp.starts_with(&format!("HTTP/1.1 {expected_status}\r\n")),
            "expected {expected_status}, got: {resp}"
        );
        assert!(resp.contains("Connection: close\r\n"), "{resp}");
        assert!(!resp.contains("Connection: keep-alive"), "{resp}");
    }

    // POST /api/shutdown returns 200 OK but must still force Connection: close.
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let shutdown_state = Arc::new(
        HttpAppState::new(test_endpoints(), false, Arc::clone(&shutdown_flag), host).unwrap(),
    );
    let shut_resp = send_http_without_half_close(
        &shutdown_state,
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(shut_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{shut_resp}");
    assert!(shut_resp.contains("Connection: close\r\n"), "{shut_resp}");
    assert!(shutdown_flag.load(Ordering::SeqCst));

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn idle_keep_alive_connection_closes_promptly_on_shutdown_without_408() {
    let (tmp_root, host) = temp_host("keep-alive-shutdown");
    let shutdown = Arc::new(AtomicBool::new(false));
    let state =
        Arc::new(HttpAppState::new(test_endpoints(), false, Arc::clone(&shutdown), host).unwrap());

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(&state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });

    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = std::io::BufReader::new(client.try_clone().unwrap());

    client
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n")
        .unwrap();
    client.flush().unwrap();
    let (headers, _) = read_http_response(&mut reader);
    assert!(headers.starts_with("HTTP/1.1 200 OK\r\n"), "{headers}");
    assert!(headers.contains("Connection: keep-alive\r\n"), "{headers}");

    // Let the handler thread enter its idle-wait read slice before signalling shutdown.
    std::thread::sleep(Duration::from_millis(30));
    let started = Instant::now();
    shutdown.store(true, Ordering::SeqCst);
    let mut trailing = Vec::new();
    reader.read_to_end(&mut trailing).unwrap();
    srv_handle.join().unwrap();
    let elapsed = started.elapsed();

    assert!(
        trailing.is_empty(),
        "idle keep-alive socket must close silently without 408, got: {:?}",
        String::from_utf8_lossy(&trailing)
    );
    assert!(
        elapsed < Duration::from_millis(500),
        "idle keep-alive socket took too long to close on shutdown: {elapsed:?}"
    );

    // An idle keep-alive socket that reaches its idle timeout returns Empty rather than Timeout.
    let idle_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let idle_addr = idle_listener.local_addr().unwrap();
    let _idle_client = TcpStream::connect(idle_addr).unwrap();
    let (idle_server, _) = idle_listener.accept().unwrap();
    let mut idle_reader = std::io::BufReader::new(idle_server);
    let never_shutdown = AtomicBool::new(false);
    let idle_res = super::parser::read_request_head_with_idle_wait(
        &mut idle_reader,
        Duration::from_millis(60),
        &never_shutdown,
    );
    assert!(
        matches!(idle_res, Err(super::parser::HeadParseError::Empty)),
        "idle keep-alive timeout must return HeadParseError::Empty"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn keep_alive_backpressure_forces_connection_close_at_half_connection_cap() {
    let (tmp_root, host) = temp_host("keep-alive-backpressure");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let mut guards = Vec::new();
    for _ in 0..(MAX_CONNS / 2 - 1) {
        guards.push(state.try_acquire_conn().expect("slot below half cap"));
    }
    assert_eq!(state.total_active_conns(), MAX_CONNS / 2 - 1);

    // Below MAX_CONNS / 2, keep-alive remains enabled.
    let below_cap = send_raw_http(
        &state,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(below_cap.starts_with("HTTP/1.1 200 OK\r\n"), "{below_cap}");
    assert!(
        below_cap.contains("Connection: keep-alive\r\n"),
        "expected keep-alive below backpressure threshold: {below_cap}"
    );

    // Reaching MAX_CONNS / 2 forces Connection: close without waiting for client half-close.
    guards.push(state.try_acquire_conn().expect("slot at half cap"));
    assert_eq!(state.total_active_conns(), MAX_CONNS / 2);

    let at_cap = send_http_without_half_close(
        &state,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(at_cap.starts_with("HTTP/1.1 200 OK\r\n"), "{at_cap}");
    assert!(
        at_cap.contains("Connection: close\r\n"),
        "expected Connection: close under backpressure: {at_cap}"
    );
    assert!(!at_cap.contains("Connection: keep-alive"), "{at_cap}");

    drop(guards);
    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn streaming_file_download_returns_exact_bytes_and_headers_across_chunks() {
    let (tmp_root, host) = temp_host("stream-download");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let (sid, _) = state.create_session().unwrap();

    // Multi-chunk payload (> 64 KiB) to exercise buffered streaming across multiple read/write rounds.
    let payload: Vec<u8> = (0usize..(192 * 1024 + 37))
        .map(|i| ((i * 31 + 17) % 251) as u8)
        .collect();
    let (tok, _) = state
        .files
        .put(&sid, "book-export.pdf", "application/pdf", &payload)
        .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(&state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        handle_connection(stream, &st).unwrap();
    });

    let mut client = TcpStream::connect(addr).unwrap();
    client
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = std::io::BufReader::new(client.try_clone().unwrap());

    // 1. HEAD /api/files/<tok> reports exact Content-Length and headers without sending body bytes.
    client
        .write_all(
            format!(
                "HEAD /api/files/{tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    client.flush().unwrap();
    let (head_headers, head_len) = read_http_headers(&mut reader);
    assert!(
        head_headers.starts_with("HTTP/1.1 200 OK\r\n"),
        "{head_headers}"
    );
    assert_eq!(head_len, payload.len());
    assert!(head_headers.contains("Content-Type: application/pdf\r\n"));
    assert!(
        head_headers.contains("Content-Disposition: attachment; filename=\"book-export.pdf\"\r\n")
    );
    assert!(head_headers.contains("Cache-Control: no-store\r\n"));
    assert!(head_headers.contains("Connection: keep-alive\r\n"));
    assert_eq!(
        state.files.output_fetched(&tok),
        Some(false),
        "HEAD does not count as a download"
    );

    // 2. GET /api/files/<tok> on the same connection streams exact multi-chunk bytes.
    client
        .write_all(
            format!(
                "GET /api/files/{tok} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            )
            .as_bytes(),
        )
        .unwrap();
    client.flush().unwrap();
    let (get_headers, get_body) = read_http_response(&mut reader);
    assert!(
        get_headers.starts_with("HTTP/1.1 200 OK\r\n"),
        "{get_headers}"
    );
    assert!(get_headers.contains("Content-Type: application/pdf\r\n"));
    assert!(
        get_headers.contains("Content-Disposition: attachment; filename=\"book-export.pdf\"\r\n")
    );
    assert!(get_headers.contains("Connection: keep-alive\r\n"));
    assert_eq!(get_body, payload);

    // 3. Follow-up request proves stream framing remained aligned after streaming download.
    client
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nConnection: close\r\n\r\n")
        .unwrap();
    client.flush().unwrap();
    let (h3, _) = read_http_response(&mut reader);
    assert!(h3.starts_with("HTTP/1.1 200 OK\r\n"), "{h3}");
    assert!(h3.contains("Connection: close\r\n"), "{h3}");
    // The server marks the download after the last body byte, so read it only once the next
    // response on this connection proves that request finished.
    assert_eq!(
        state.files.output_fetched(&tok),
        Some(true),
        "a full GET frees the output for other sessions' eviction"
    );

    let mut trailing = Vec::new();
    reader.read_to_end(&mut trailing).unwrap();
    assert!(trailing.is_empty());
    srv_handle.join().unwrap();

    // 4. Truncated file during write_stream_response returns UnexpectedEof so the socket is dropped.
    fs::create_dir_all(&tmp_root).unwrap();
    let trunc_path = tmp_root.join("truncated.bin");
    fs::write(&trunc_path, b"short").unwrap();
    let mut trunc_file = fs::File::open(&trunc_path).unwrap();
    let trunc_listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let trunc_addr = trunc_listener.local_addr().unwrap();
    let sink_handle = std::thread::spawn(move || {
        let mut sock = TcpStream::connect(trunc_addr).unwrap();
        let mut sink = Vec::new();
        let _ = sock.read_to_end(&mut sink);
    });
    let (mut trunc_stream, _) = trunc_listener.accept().unwrap();
    let err = super::responses::write_stream_response(
        &mut trunc_stream,
        "200 OK",
        &mut trunc_file,
        1024,
        super::responses::ResponseOptions {
            keep_alive: true,
            ..Default::default()
        },
    )
    .expect_err("truncated file must fail with UnexpectedEof");
    assert_eq!(err.kind(), std::io::ErrorKind::UnexpectedEof);
    drop(trunc_stream);
    sink_handle.join().unwrap();

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn busy_session_inflight_cap_prevents_starving_health_and_other_clients() {
    let (tmp_root, host) = temp_host("busy-session-cap");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let (busy_sid, busy_srv) = state.create_session().unwrap();
    // Hold the busy session's mutex to simulate a long-running compile.
    let busy_lock = busy_srv.lock().unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let accept_state = Arc::clone(&state);
    let stop_accept = Arc::new(AtomicBool::new(false));
    let stop_flag = Arc::clone(&stop_accept);
    listener.set_nonblocking(true).unwrap();
    let accept_handle = std::thread::spawn(move || {
        while !stop_flag.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    dispatch_accepted_connection(stream, &accept_state);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    // Launch MAX_CONNS (32) concurrent requests against the single busy session.
    let ping_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let raw_busy_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {busy_sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
        ping_body.len()
    );

    let mut handles = Vec::with_capacity(MAX_CONNS);
    for _ in 0..MAX_CONNS {
        let req = raw_busy_req.clone();
        handles.push(std::thread::spawn(move || {
            let mut client = TcpStream::connect(addr).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            client.write_all(req.as_bytes()).unwrap();
            client.flush().unwrap();
            let mut resp = String::new();
            client.read_to_string(&mut resp).unwrap();
            resp
        }));
    }

    // Wait briefly so the 4 allowed waiters block on busy_srv and excess requests receive 503.
    let deadline = Instant::now() + Duration::from_secs(5);
    while state.total_active_conns() == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    std::thread::sleep(Duration::from_millis(80));

    // While the busy session is STILL locked and saturated with 32 concurrent requests,
    // `/health` and a second client's `initialize` must both succeed immediately.
    let mut health_client = TcpStream::connect(addr).unwrap();
    health_client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    health_client
        .write_all(b"GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nConnection: close\r\n\r\n")
        .unwrap();
    let mut health_resp = String::new();
    health_client.read_to_string(&mut health_resp).unwrap();
    assert!(
        health_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "/health must not starve while one session is busy: {health_resp}"
    );

    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let init_req = format!(
        "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
        init_body.len()
    );
    let mut init_client = TcpStream::connect(addr).unwrap();
    init_client
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    init_client.write_all(init_req.as_bytes()).unwrap();
    let mut init_resp = String::new();
    init_client.read_to_string(&mut init_resp).unwrap();
    assert!(
        init_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "a second client's initialize must succeed while one session is busy: {init_resp}"
    );

    // Release the busy session so the queued waiters finish cleanly.
    drop(busy_lock);

    let mut busy_503 = 0usize;
    let mut ok_200 = 0usize;
    for h in handles {
        let resp = h.join().unwrap();
        if resp.starts_with("HTTP/1.1 503 Service Unavailable\r\n") {
            assert!(
                resp.contains("\"code\":\"server_busy\""),
                "503 response must carry structured server_busy code: {resp}"
            );
            busy_503 += 1;
        } else if resp.starts_with("HTTP/1.1 200 OK\r\n") {
            ok_200 += 1;
        } else {
            panic!("unexpected response status from busy session burst: {resp}");
        }
    }
    assert!(
        busy_503 >= MAX_CONNS - 8,
        "expected excess requests to fail fast with 503 server_busy (got {busy_503} x 503, {ok_200} x 200)"
    );
    assert!(ok_200 >= 1, "at least one allowed waiter should succeed");

    stop_accept.store(true, Ordering::Relaxed);
    accept_handle.join().unwrap();
    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_structured_errors_skip_file_output_bookshelf_download_and_font_name() {
    let (tmp_root, host) = temp_host("structured-http-routes");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let (sid, srv) = state.create_session().unwrap();

    // 1. 0-byte upload returns structured invalid_input with reason empty_file.
    let empty_upload = send_raw_http(
        &state,
        &format!(
            "POST /api/upload?filename=empty.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: 0\r\n\r\n"
        ),
    );
    assert!(
        empty_upload.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{empty_upload}"
    );
    let empty_json: serde_json::Value =
        serde_json::from_str(empty_upload.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(empty_json["code"], "invalid_input");
    assert_eq!(empty_json["reason"], "empty_file");

    // 2. 404 on /api/files/* and /api/asset returns structured JSON with code asset_not_found,
    //    and HEAD returns empty body with 404.
    for path in ["/api/files/nonexistent", "/api/asset?id=missing"] {
        let get_404 = send_raw_http(
            &state,
            &format!(
                "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(
            get_404.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "{path}: {get_404}"
        );
        assert!(
            get_404.contains("Content-Type: application/json"),
            "{path}: {get_404}"
        );
        let body: serde_json::Value =
            serde_json::from_str(get_404.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["code"], "asset_not_found", "{path}: {body}");

        let head_404 = send_raw_http(
            &state,
            &format!(
                "HEAD {path} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(
            head_404.starts_with("HTTP/1.1 404 Not Found\r\n"),
            "HEAD {path}: {head_404}"
        );
        assert_eq!(head_404.split("\r\n\r\n").nth(1), Some(""));
    }

    // 3. /api/impose/preview returns full structured range error without wrapper prefix.
    let mut bad_spec = serde_json::to_value(ImpositionSpec::default()).unwrap();
    bad_spec["creep_mm"] = serde_json::json!(999.0);
    let bad_impose = serde_json::json!({
        "spec": bad_spec,
        "query": { "logical_pages": 32, "source_page_w_mm": 140.0, "source_page_h_mm": 216.0 }
    })
    .to_string();
    let impose_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/impose/preview HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_impose}",
            bad_impose.len()
        ),
    );
    assert!(
        impose_resp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{impose_resp}"
    );
    let impose_err: serde_json::Value =
        serde_json::from_str(impose_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(impose_err["code"], "invalid_input");
    assert!(
        !impose_err["error"]
            .as_str()
            .unwrap_or("")
            .starts_with("invalid imposition preview request:"),
        "impose preview error should not prepend redundant wrapper prefix: {impose_err}"
    );
    assert!(
        impose_err["range"].is_object(),
        "impose preview range error must carry structured range: {impose_err}"
    );

    // 4. X-Quire-Skip-File-Output: 1 skips writing compiled PDF to FileStore, while default compile writes it.
    {
        let mut guard = srv.lock().unwrap();
        for bytes in crate::assets::system_fonts::BUNDLED_LIBERATION_SERIF {
            guard.session.add_font_bytes(bytes.to_vec());
        }
        guard
            .session
            .load_project_archive(&one_chapter_archive())
            .unwrap();
    }
    let compile_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 10,
        "method": "tools/call",
        "params": { "name": "compile_book", "arguments": { "volume_id": 1 } }
    })
    .to_string();
    let skipped_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nX-Quire-Skip-File-Output: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{compile_body}",
            compile_body.len()
        ),
    );
    assert!(
        skipped_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{skipped_resp}"
    );
    let skipped_rpc: serde_json::Value =
        serde_json::from_str(skipped_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let skipped_payload: serde_json::Value = serde_json::from_str(
        skipped_rpc["result"]["content"][0]["text"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(
        skipped_payload.get("download_url").is_none(),
        "skip-file-output compile must omit download_url: {skipped_payload}"
    );
    assert!(
        skipped_payload["total_pages"].as_u64().unwrap_or(0) > 0,
        "skip-file-output compile must still return diagnostics: {skipped_payload}"
    );

    let full_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{compile_body}",
            compile_body.len()
        ),
    );
    let full_rpc: serde_json::Value =
        serde_json::from_str(full_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let full_payload: serde_json::Value =
        serde_json::from_str(full_rpc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    let dl_url = full_payload["download_url"]
        .as_str()
        .expect("standard compile_book must include download_url");
    let dl_tok = dl_url.rsplit('/').next().unwrap();
    assert!(
        state.files.get_for_session(dl_tok, &sid).is_some(),
        "standard compile_book must store PDF in FileStore"
    );

    // 5. GET /api/bookshelf/download serves saved .quire bytes and rejects missing/bad IDs.
    let save_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 11,
        "method": "tools/call",
        "params": { "name": "save_to_bookshelf", "arguments": { "project_id": "shelf-dl-book" } }
    })
    .to_string();
    let save_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{save_body}",
            save_body.len()
        ),
    );
    assert!(save_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{save_resp}");

    let dl_bytes_resp = send_raw_http_bytes(
        &state,
        format!(
            "GET /api/bookshelf/download?id=shelf-dl-book HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        )
        .as_bytes(),
    );
    let hdr_end = dl_bytes_resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap();
    let dl_hdrs = std::str::from_utf8(&dl_bytes_resp[..hdr_end]).unwrap();
    let dl_body = &dl_bytes_resp[hdr_end + 4..];
    assert!(dl_hdrs.starts_with("HTTP/1.1 200 OK\r\n"), "{dl_hdrs}");
    assert!(
        dl_body.starts_with(b"PK\x03\x04"),
        "bookshelf download must return valid .quire zip archive"
    );

    for kind in ["download", "cover"] {
        let stale = send_raw_http(
            &state,
            &format!(
                "GET /api/bookshelf/{kind}?id=shelf-dl-book&book_key=stale HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
            ),
        );
        assert!(stale.starts_with("HTTP/1.1 409 Conflict\r\n"), "{stale}");
        assert!(stale.contains("\"code\":\"bookshelf_changed\""), "{stale}");
    }
    let missing_dl = send_raw_http(
        &state,
        &format!(
            "GET /api/bookshelf/download?id=no-such-book HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(
        missing_dl.starts_with("HTTP/1.1 404 Not Found\r\n"),
        "{missing_dl}"
    );
    assert!(missing_dl.contains("\"code\":\"asset_not_found\""));

    let bad_dl = send_raw_http(
        &state,
        &format!(
            "GET /api/bookshelf/download?id=../escape HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(
        bad_dl.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{bad_dl}"
    );
    assert!(bad_dl.contains("\"code\":\"invalid_input\""));

    // 6. POST /api/font-name preserves Unicode font filenames via core library_rules.
    let font_name_body = serde_json::json!({ "filename": "源ノ明朝.otf" }).to_string();
    let font_name_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/font-name HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{font_name_body}",
            font_name_body.len()
        ),
    );
    assert!(
        font_name_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{font_name_resp}"
    );
    let font_name_json: serde_json::Value =
        serde_json::from_str(font_name_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(font_name_json["stored_name"], "源ノ明朝.otf");
    assert_eq!(font_name_json["key"], "源ノ明朝.otf");

    for (path, body, expected) in [
        (
            "ornament-name",
            serde_json::json!({"filename":"f.svg","typed":"Οσ1","existing":["ΟΣ1"]}),
            serde_json::json!("ΟΣ1"),
        ),
        (
            "ornament-name",
            serde_json::json!({"filename":"f.svg","typed":"COM¹","existing":[]}),
            serde_json::json!(null),
        ),
        (
            "ornament-name",
            serde_json::json!({"filename":"花.png","typed":"","existing":["Ornament"]}),
            serde_json::json!("ornament-2"),
        ),
        (
            "font-name",
            serde_json::json!({"filename":"Book.ttf","header_base64":"UEsDBA=="}),
            serde_json::json!(true),
        ),
    ] {
        let size = body.to_string().len();
        let response = send_raw_http(
            &state,
            &format!(
                "POST /api/{path} HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {size}\r\n\r\n{body}",
            ),
        );
        assert!(response.starts_with("HTTP/1.1 200 OK"), "{response}");
        let result: serde_json::Value =
            serde_json::from_str(response.split_once("\r\n\r\n").unwrap().1).unwrap();
        let field = if path == "font-name" { "zip" } else { "id" };
        assert_eq!(result.get(field), Some(&expected));
    }

    // Non-font pre-checks return HTTP 200 with stored_name: null + structured error code
    // so browsers do not log console errors on expected upload rejections.
    let bad_font_body = serde_json::json!({
        "filename": "notes.txt",
        "header_base64": "bm90IGEgZm9udA==",
    })
    .to_string();
    let bad_font_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/font-name HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_font_body}",
            bad_font_body.len()
        ),
    );
    assert!(
        bad_font_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{bad_font_resp}"
    );
    let bad_font_json: serde_json::Value =
        serde_json::from_str(bad_font_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(bad_font_json["stored_name"].is_null());
    assert_eq!(bad_font_json["code"], "invalid_input");

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn dictionaries_and_review_words_http_round_trip() {
    use base64::Engine as _;
    use quire_core::model::{Block, Inline};
    use std::io::Cursor;

    let (tmp_root, host) = temp_host("dicts-review");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let (sid, srv) = state.create_session().unwrap();

    // Load a manuscript with scan artifacts, source markers, repeated proper name, and a typo.
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::Paragraph {
                content: vec![Inline::Text(
                    "Cthulhu met Cthulhu in this etext about l0ve and para- graph with a typoo."
                        .into(),
                )],
                align: None,
            }],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    srv.lock()
        .unwrap()
        .session
        .load_project_archive(&archive)
        .unwrap();

    // 1. GET /api/dictionaries starts empty.
    let list0 = send_raw_http(
        &state,
        "GET /api/dictionaries HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(list0.starts_with("HTTP/1.1 200 OK\r\n"), "{list0}");
    let list0_json: serde_json::Value =
        serde_json::from_str(list0.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(list0_json["dictionaries"].as_array().unwrap().len(), 0);

    // 2. Review Words works with zero dictionary for scan & source artifacts.
    let art_body = serde_json::json!({
        "include_artifacts": true,
        "include_source_markers": true,
        "include_unknown_words": true
    })
    .to_string();
    let art_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{art_body}",
            art_body.len()
        ),
    );
    assert!(art_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{art_resp}");
    let art_json: serde_json::Value =
        serde_json::from_str(art_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(art_json.get("dictionary_id").is_none_or(|v| v.is_null()));
    let art_words: Vec<&str> = art_json["groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|g| g["word"].as_str())
        .collect();
    assert!(
        art_words.contains(&"etext"),
        "expected etext in {art_words:?}"
    );
    assert!(
        art_words.contains(&"l0ve"),
        "expected l0ve in {art_words:?}"
    );
    assert!(
        art_words.iter().any(|w| w.contains("para-")),
        "expected broken hyphen in {art_words:?}"
    );
    assert!(
        !art_words.contains(&"Cthulhu"),
        "without dictionary, unknown words must not fire: {art_words:?}"
    );

    // 3. Path traversal dictionary ID is rejected with 400 invalid_input.
    let bad_pair = serde_json::json!({
        "id": "../escape",
        "name": "Evil",
        "aff_b64": base64::engine::general_purpose::STANDARD.encode("SET UTF-8\n"),
        "dic_b64": base64::engine::general_purpose::STANDARD.encode("1\nhello\n"),
    })
    .to_string();
    let bad_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/dictionaries HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{bad_pair}",
            bad_pair.len()
        ),
    );
    assert!(
        bad_resp.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{bad_resp}"
    );
    assert!(bad_resp.contains("\"code\":\"invalid_input\""));

    // 4. POST /api/dictionaries installs a legacy ISO8859-1 .aff+.dic pair.
    let aff_latin1 = b"SET ISO8859-1\nTRY esianrtolcdugmphbyfvkw\n";
    let mut dic_latin1 = Vec::new();
    dic_latin1.extend_from_slice(
        b"11\nmet\nin\nthis\nabout\nand\nwith\na\ntypo\ncaf\xe9\nchapter\nparagraph\n",
    );
    let pair_body = serde_json::json!({
        "id": "en-test",
        "name": "English (Test)",
        "language": "en-US",
        "source": "custom",
        "aff_b64": base64::engine::general_purpose::STANDARD.encode(aff_latin1),
        "dic_b64": base64::engine::general_purpose::STANDARD.encode(&dic_latin1),
    })
    .to_string();
    let install_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/dictionaries HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{pair_body}",
            pair_body.len()
        ),
    );
    assert!(
        install_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{install_resp}"
    );
    let install_json: serde_json::Value =
        serde_json::from_str(install_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(install_json["dictionary"]["id"], "en-test");
    assert_eq!(install_json["dictionary"]["language"], "en-US");

    // 5. POST /api/dictionaries?format=zip installs an .oxt/.zip archive (ignoring hyph_*.dic).
    let mut zip_buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut zip_buf));
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("dictionaries/hyph_de_DE.dic", opts).unwrap();
        zw.write_all(b"UTF-8\n.ab1\n").unwrap();
        zw.start_file("dictionaries/de_DE.aff", opts).unwrap();
        zw.write_all(b"SET UTF-8\n").unwrap();
        zw.start_file("dictionaries/de_DE.dic", opts).unwrap();
        zw.write_all(b"2\nBuch\nWelt\n").unwrap();
        zw.start_file("LICENSE", opts).unwrap();
        zw.write_all(b"MIT License\n").unwrap();
        zw.finish().unwrap();
    }
    let mut zip_req = format!(
        "POST /api/dictionaries?format=zip&source=custom HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/zip\r\nContent-Length: {}\r\n\r\n",
        zip_buf.len()
    )
    .into_bytes();
    zip_req.extend_from_slice(&zip_buf);
    let zip_resp = String::from_utf8(send_raw_http_bytes(&state, &zip_req)).unwrap();
    assert!(zip_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{zip_resp}");
    let zip_json: serde_json::Value =
        serde_json::from_str(zip_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(zip_json["dictionary"]["id"], "de-de");
    assert_eq!(zip_json["dictionary"]["license"], "MIT License");

    // 5b. Case-variant reinstall (`DE-DE`) updates canonical `de-de` in place with refreshed metadata.
    let de_reinstall = serde_json::json!({
        "id": "DE-DE",
        "name": "Deutsch (Aktualisiert)",
        "language": "de-DE",
        "source": "custom",
        "aff_b64": base64::engine::general_purpose::STANDARD.encode("SET UTF-8\n"),
        "dic_b64": base64::engine::general_purpose::STANDARD.encode("2\nBuch\nWelt\n"),
    })
    .to_string();
    let de_reinstall_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/dictionaries HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{de_reinstall}",
            de_reinstall.len()
        ),
    );
    assert!(
        de_reinstall_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{de_reinstall_resp}"
    );
    let de_reinstall_json: serde_json::Value =
        serde_json::from_str(de_reinstall_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(de_reinstall_json["dictionary"]["id"], "de-de");
    assert_eq!(
        de_reinstall_json["dictionary"]["name"],
        "Deutsch (Aktualisiert)"
    );
    let list_after_reinstall = send_raw_http(
        &state,
        "GET /api/dictionaries HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    let list_reinstall_json: serde_json::Value =
        serde_json::from_str(list_after_reinstall.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    let de_count = list_reinstall_json["dictionaries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["id"] == "de-de")
        .count();
    assert_eq!(
        de_count, 1,
        "case-variant reinstall must not duplicate entries"
    );

    // 5c. Foreign directory without meta.json inside dictionaries/ is refused on DELETE.
    let foreign_dir = tmp_root.join("dictionaries").join("foreign-folder");
    fs::create_dir_all(&foreign_dir).unwrap();
    fs::write(foreign_dir.join("keep.txt"), b"important").unwrap();
    let del_foreign = send_raw_http(
        &state,
        "DELETE /api/dictionaries?id=foreign-folder HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        del_foreign.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{del_foreign}"
    );
    assert!(
        foreign_dir.join("keep.txt").exists(),
        "foreign folder must not be deleted"
    );
    let _ = fs::remove_dir_all(&foreign_dir);

    // 6. Review Words with en-test groups Cthulhu (2 occurrences) and suggests "typo" for "typoo".
    let rev_body = serde_json::json!({
        "dictionary_id": "en-test",
        "include_artifacts": true,
        "include_source_markers": true,
        "include_unknown_words": true
    })
    .to_string();
    let rev_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rev_body}",
            rev_body.len()
        ),
    );
    assert!(rev_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{rev_resp}");
    let rev_json: serde_json::Value =
        serde_json::from_str(rev_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(rev_json["dictionary_id"], "en-test");
    let groups = rev_json["groups"].as_array().unwrap();
    let cthulhu = groups
        .iter()
        .find(|g| g["word"] == "Cthulhu")
        .expect("Cthulhu group");
    assert_eq!(cthulhu["count"], 2);
    let typoo = groups
        .iter()
        .find(|g| g["word"] == "typoo")
        .expect("typoo group");
    assert!(
        typoo["suggestions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "typo"),
        "expected 'typo' suggestion for 'typoo': {typoo}"
    );

    // 7. POST /api/word-occurrences returns both occurrences of Cthulhu.
    let occ_body = serde_json::json!({
        "dictionary_id": "en-test",
        "key": cthulhu["key"],
        "reason": cthulhu["reason"],
    })
    .to_string();
    let occ_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/word-occurrences HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{occ_body}",
            occ_body.len()
        ),
    );
    assert!(occ_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{occ_resp}");
    let occ_json: serde_json::Value =
        serde_json::from_str(occ_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(occ_json["total"], 2);

    // 8. Accept Cthulhu -> bumps state_version, disappears from Review Words, listed by
    //    /api/accepted-words, restored by /api/remove-accepted-words.
    let version_before_accept = rev_json["state_version"].as_u64().unwrap();
    let accept_body = serde_json::json!({ "words": ["Cthulhu"] }).to_string();
    let accept_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/accept-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{accept_body}",
            accept_body.len()
        ),
    );
    assert!(
        accept_resp.starts_with("HTTP/1.1 200 OK\r\n"),
        "{accept_resp}"
    );
    let accept_json: serde_json::Value =
        serde_json::from_str(accept_resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(accept_json["words"], serde_json::json!(["Cthulhu"]));
    assert!(
        accept_json["state_version"].as_u64().unwrap() > version_before_accept,
        "accept_words must bump state_version"
    );

    let rev_after = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rev_body}",
            rev_body.len()
        ),
    );
    let rev_after_json: serde_json::Value =
        serde_json::from_str(rev_after.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert!(
        !rev_after_json["groups"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["word"] == "Cthulhu"),
        "accepted word must not appear in review groups"
    );

    let list_acc = send_raw_http(
        &state,
        &format!(
            "POST /api/accepted-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
    );
    assert!(list_acc.starts_with("HTTP/1.1 200 OK\r\n"), "{list_acc}");
    let list_acc_json: serde_json::Value =
        serde_json::from_str(list_acc.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(list_acc_json["words"], serde_json::json!(["Cthulhu"]));

    let rm_acc = send_raw_http(
        &state,
        &format!(
            "POST /api/remove-accepted-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{accept_body}",
            accept_body.len()
        ),
    );
    assert!(rm_acc.starts_with("HTTP/1.1 200 OK\r\n"), "{rm_acc}");
    let rm_acc_json: serde_json::Value =
        serde_json::from_str(rm_acc.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(rm_acc_json["words"], serde_json::json!([]));

    for (method, expected) in [("POST", 1), ("GET", 1), ("DELETE", 0), ("GET", 0)] {
        let body = if method == "GET" { "" } else { &accept_body };
        let response = send_raw_http(
            &state,
            &format!(
                "{method} /api/accepted-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(response.starts_with("HTTP/1.1 200 OK\r\n"), "{response}");
        let listed: serde_json::Value =
            serde_json::from_str(response.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(listed["total"], expected);
    }

    // 8b. POST /api/list-accepted-words handles filters up to MAX_WORD_FILTER_CHARS (well past the
    //     16 KiB header cap), rejects filters past MAX_WORD_FILTER_CHARS identically to WASM, and
    //     duplicate JSON object/map keys are rejected across /mcp and /api/* routes.
    let long_cjk = "漢".repeat(quire_core::policy::MAX_WORD_FILTER_CHARS);
    let long_body = serde_json::json!({ "filter": long_cjk }).to_string();
    let long_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/list-accepted-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{long_body}",
            long_body.len()
        ),
    );
    assert!(long_resp.starts_with("HTTP/1.1 200 OK\r\n"), "{long_resp}");
    let over_cjk = "漢".repeat(quire_core::policy::MAX_WORD_FILTER_CHARS + 1);
    let over_body = serde_json::json!({ "filter": over_cjk }).to_string();
    let over_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/list-accepted-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{over_body}",
            over_body.len()
        ),
    );
    assert!(
        over_resp.starts_with("HTTP/1.1 400 Bad Request\r\n")
            && over_resp.contains("invalid_input"),
        "filter past MAX_WORD_FILTER_CHARS must return invalid_input: {over_resp}"
    );
    let dup_rpc = r#"{"jsonrpc":"2.0","id":9,"method":"tools/call","params":{"name":"set_typography","arguments":{"volume_id":1,"patch":{"chapter_overrides":{"1":null,"1":{"tracking_em":0.05}}}}}}"#;
    let dup_resp = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{dup_rpc}",
            dup_rpc.len()
        ),
    );
    assert!(
        dup_resp.contains("duplicate field"),
        "duplicate JSON key must be rejected over HTTP MCP: {dup_resp}"
    );
    let mut stdio_srv = crate::mcp::McpServer::new();
    let stdio_dup = stdio_srv
        .handle_message(dup_rpc, None)
        .expect("parse error response");
    assert!(
        stdio_dup["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("duplicate field"),
        "duplicate JSON key must be rejected over stdio MCP: {stdio_dup}"
    );
    let dup_review = r#"{"filter":"a","filter":"b"}"#;
    let dup_review_resp = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{dup_review}",
            dup_review.len()
        ),
    );
    assert!(
        dup_review_resp.starts_with("HTTP/1.1 400 Bad Request\r\n")
            && dup_review_resp.contains("duplicate field"),
        "duplicate JSON key in flattened HTTP body must be rejected: {dup_review_resp}"
    );

    // 9. DELETE /api/dictionaries rejects body with 413, removes en-test, and clears session cache.
    let del_with_body = send_raw_http(
        &state,
        "DELETE /api/dictionaries?id=en-test HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 2\r\n\r\n{}",
    );
    assert!(
        del_with_body.starts_with("HTTP/1.1 413 Payload Too Large\r\n"),
        "{del_with_body}"
    );
    let del_ok = send_raw_http(
        &state,
        &format!(
            "DELETE /api/dictionaries?id=EN-TEST HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(del_ok.starts_with("HTTP/1.1 200 OK\r\n"), "{del_ok}");
    let del_json: serde_json::Value =
        serde_json::from_str(del_ok.split("\r\n\r\n").nth(1).unwrap()).unwrap();
    assert_eq!(del_json["removed"], true);
    assert_eq!(del_json["id"], "en-test");

    let missing_dict = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{rev_body}",
            rev_body.len()
        ),
    );
    assert!(
        missing_dict.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{missing_dict}"
    );
    assert!(missing_dict.contains("\"code\":\"asset_not_found\""));

    // 10. PDF source projects reject Review Words with unsupported_for_pdf.
    let pdf =
        quire_core::impose::generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    srv.lock()
        .unwrap()
        .session
        .import_pdf(Some("scan.pdf"), pdf)
        .unwrap();
    let pdf_rev = send_raw_http(
        &state,
        &format!(
            "POST /api/review-words HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{art_body}",
            art_body.len()
        ),
    );
    assert!(
        pdf_rev.starts_with("HTTP/1.1 400 Bad Request\r\n"),
        "{pdf_rev}"
    );
    assert!(pdf_rev.contains("\"code\":\"unsupported_for_pdf\""));

    let _ = fs::remove_dir_all(&tmp_root);
}
