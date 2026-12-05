use std::fs;
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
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

use super::parser::{
    HEADER_READ_DEADLINE, LAN_HEADER_READ_DEADLINE, percent_decode, prefers_json_over_html,
};
use super::router::{handle_connection, header_read_deadline_for_peer, with_session};
use super::security::is_loopback_peer;
use super::session_table::{
    CreateSessionError, HttpAppState, IDLE_LOADED_EVICT_AFTER, MAX_CONNS_PER_LAN_IP, MAX_LAN_CONNS,
    MAX_LAN_SESSIONS, MAX_LOOPBACK_CONNS, MAX_LOOPBACK_SESSIONS, SessionPool, SharedSession,
};
use super::{ServerEndpoints, dispatch_accepted_connection};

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
            lan_enabled: false,
            lan_host: None,
            auth_token: None,
            local_mcp_url: "http://127.0.0.1:0/mcp".into(),
            lan_mcp_url: None,
        },
        false,
        Arc::new(AtomicBool::new(false)),
        host1,
    )
    .unwrap();

    // Fill all 32 slots with EMPTY sessions -> 33rd session evicts oldest empty session (no DoS lockout!).
    let mut empty_ids = Vec::new();
    for _ in 0..MAX_LOOPBACK_SESSIONS {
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
            lan_enabled: false,
            lan_host: None,
            auth_token: None,
            local_mcp_url: "http://127.0.0.1:0/mcp".into(),
            lan_mcp_url: None,
        },
        false,
        Arc::new(AtomicBool::new(false)),
        host2,
    )
    .unwrap();
    let mut loaded_ids = Vec::new();
    for _ in 0..MAX_LOOPBACK_SESSIONS {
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
fn phase2_http_endpoints_serve_assets_theme_css_and_loopback_only_shutdown() {
    let (tmp_root, host) = temp_host("phase2");
    let tmp_theme = host.theme_css().path().to_path_buf();

    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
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
    assert!(initial_info.contains("\"custom_theme_css_present\":false"));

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

    let custom_ok = send_raw_http(
        &state,
        &format!(
            "GET /api/asset?id=orn-1 HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\n\r\n"
        ),
    );
    assert!(custom_ok.starts_with("HTTP/1.1 200 OK"));

    // 4. Non-loopback peer is denied shutdown even on a loopback server; loopback triggers shutdown.
    let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
    let remote_shut = send_raw_http_from(
        &state,
        Some(remote_peer),
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(
        remote_shut.starts_with("HTTP/1.1 403 Forbidden"),
        "{remote_shut}"
    );
    assert!(!shutdown_flag.load(Ordering::SeqCst));
    let shut_ok = send_raw_http(
        &state,
        "POST /api/shutdown HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 0\r\n\r\n",
    );
    assert!(shut_ok.starts_with("HTTP/1.1 200 OK"));
    assert!(shutdown_flag.load(Ordering::SeqCst));

    // 5. LAN mode refuses POST /api/shutdown with 403 and hides host theme path in /api/info.
    let lan_shutdown = Arc::new(AtomicBool::new(false));
    let lan_state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
            false,
            Arc::clone(&lan_shutdown),
            Arc::clone(&host),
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
    let mut auth_ep = test_endpoints(false);
    auth_ep.auth_token = Some("bindery-secret".into());
    let auth_state = Arc::new(
        HttpAppState::new(
            auth_ep,
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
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

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_cross_session_asset_sync_serves_and_evicts_via_api_asset() {
    let (tmp_root, host) = temp_host("cross-session-http");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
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
            "name": "local_assets",
            "arguments": {
                "action": "register_asset",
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

    // Session A removes `star-orn` -> Session B immediately sees 404 and drops it from custom_assets!
    let rm_body = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": "local_assets",
            "arguments": {
                "action": "remove",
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
fn compile_limit_override_is_host_only_in_lan_mode() {
    let (tmp_root, host) = temp_host("compile-limit");
    let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
    let mapped_loopback: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
    assert!(is_loopback_peer(mapped_loopback));
    assert!(!is_loopback_peer(remote_peer));

    let post_limit = |state: &Arc<HttpAppState>, peer: Option<IpAddr>, host_hdr: &str| {
        let (sid, _) = state.create_session().ok().unwrap();
        let body = r#"{"max_pages":1200}"#;
        send_raw_http_from(
            state,
            peer,
            &format!(
                "POST /api/compile-limit HTTP/1.1\r\nHost: {host_hdr}\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    };
    let get_info = |state: &Arc<HttpAppState>, peer: Option<IpAddr>, host_hdr: &str| {
        send_raw_http_from(
            state,
            peer,
            &format!("GET /api/info HTTP/1.1\r\nHost: {host_hdr}\r\n\r\n"),
        )
    };

    // (a) Loopback-only server: override allowed.
    let loop_state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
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
            host,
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
        lan_remote
            .contains("Compile-limit override is restricted to the host machine in --lan mode.")
    );
    let lan_remote_info = get_info(&lan_state, Some(remote_peer), "192.168.1.10:7420");
    assert!(lan_remote_info.contains("\"can_override_compile_limit\":false"));

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_security_hardening_lan_origin_host_rebinding_session_id_and_body_caps() {
    let (tmp_root, host) = temp_host("security");
    let lan_state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );
    let loop_state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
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
fn impose_preview_endpoint_returns_geometry_and_summary() {
    let (tmp_root, host) = temp_host("impose-preview");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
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

fn send_dispatched_http_from(
    state: &Arc<HttpAppState>,
    peer_ip: IpAddr,
    raw_req: Option<&str>,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let st = Arc::clone(state);
    let srv_handle = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        dispatch_accepted_connection(stream, peer_ip, &st);
    });
    let mut client = TcpStream::connect(addr).unwrap();
    if let Some(req) = raw_req {
        client.write_all(req.as_bytes()).unwrap();
        client.flush().unwrap();
    }
    let mut resp = String::new();
    client.read_to_string(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
}

#[test]
fn lan_connection_pool_isolates_loopback_and_enforces_per_ip_caps() {
    let (tmp_root, host) = temp_host("conn-pool");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );

    let lo4: IpAddr = "127.0.0.1".parse().unwrap();
    let lo6: IpAddr = "::1".parse().unwrap();
    let lo_mapped: IpAddr = "::ffff:127.0.0.1".parse().unwrap();
    let lan_a: IpAddr = "192.168.1.42".parse().unwrap();
    let lan_a_mapped: IpAddr = "::ffff:192.168.1.42".parse().unwrap();
    let lan_b: IpAddr = "192.168.1.43".parse().unwrap();
    let lan_c: IpAddr = "192.168.1.44".parse().unwrap();
    let lan_d: IpAddr = "192.168.1.45".parse().unwrap();

    // Non-loopback LAN peers receive the tighter slowloris header deadline.
    assert_eq!(header_read_deadline_for_peer(lo4), HEADER_READ_DEADLINE);
    assert_eq!(header_read_deadline_for_peer(lo6), HEADER_READ_DEADLINE);
    assert_eq!(
        header_read_deadline_for_peer(lo_mapped),
        HEADER_READ_DEADLINE
    );
    assert_eq!(
        header_read_deadline_for_peer(lan_a),
        LAN_HEADER_READ_DEADLINE
    );
    assert_eq!(
        header_read_deadline_for_peer(lan_a_mapped),
        LAN_HEADER_READ_DEADLINE
    );

    // 1. Filling all per-IP LAN slots rejects the 9th connection from that IP (including its
    //    IPv4-mapped IPv6 form) while another LAN IP and loopback still succeed.
    let mut lan_guards = Vec::new();
    for _ in 0..MAX_CONNS_PER_LAN_IP {
        lan_guards.push(
            state
                .try_acquire_conn(lan_a)
                .expect("LAN peer within per-IP limit"),
        );
    }
    assert!(state.try_acquire_conn(lan_a).is_none());
    assert!(
        state.try_acquire_conn(lan_a_mapped).is_none(),
        "IPv4-mapped IPv6 peer must share the canonical per-IP bucket"
    );
    // IPv6 peers sharing a /64 prefix share one per-peer bucket (privacy-address isolation),
    // while a distinct /64 prefix gets its own bucket.
    {
        let mut v6_guards = Vec::new();
        for host_part in 1..=MAX_CONNS_PER_LAN_IP {
            let ip: IpAddr = format!("fd00:1:2:3::{host_part:x}").parse().unwrap();
            v6_guards.push(
                state
                    .try_acquire_conn(ip)
                    .expect("IPv6 /64 within per-peer limit"),
            );
        }
        let same_prefix: IpAddr = "fd00:1:2:3::ffff".parse().unwrap();
        assert!(
            state.try_acquire_conn(same_prefix).is_none(),
            "distinct interface ID in same IPv6 /64 must share per-peer cap"
        );
        let other_prefix: IpAddr = "fd00:1:2:4::1".parse().unwrap();
        let other = state
            .try_acquire_conn(other_prefix)
            .expect("distinct IPv6 /64 prefix should have its own bucket");
        drop(other);
        drop(v6_guards);
    }
    {
        let other_lan = state
            .try_acquire_conn(lan_b)
            .expect("distinct LAN IP should still acquire");
        let lo = state
            .try_acquire_conn(lo4)
            .expect("loopback should still acquire");
        assert_eq!(state.total_active_conns(), MAX_CONNS_PER_LAN_IP + 2);
        drop(other_lan);
        drop(lo);
    }
    assert_eq!(state.total_active_conns(), MAX_CONNS_PER_LAN_IP);

    // 2. Filling all MAX_LAN_CONNS slots across multiple LAN IPs rejects additional LAN peers
    //    with None / 503 while loopback peers (127.0.0.1, ::1, ::ffff:127.0.0.1) still acquire
    //    slots and serve 200 OK.
    for ip in [lan_b, lan_c] {
        for _ in 0..MAX_CONNS_PER_LAN_IP {
            lan_guards.push(state.try_acquire_conn(ip).expect("LAN slot"));
        }
    }
    assert_eq!(lan_guards.len(), MAX_LAN_CONNS);
    assert_eq!(state.total_active_conns(), MAX_LAN_CONNS);
    assert!(
        state.try_acquire_conn(lan_d).is_none(),
        "LAN pool should reject once MAX_LAN_CONNS slots are held"
    );

    let lan_rejected = send_dispatched_http_from(&state, lan_d, None);
    assert!(
        lan_rejected.starts_with("HTTP/1.1 503 Service Unavailable"),
        "over-capacity LAN peer must get 503: {lan_rejected}"
    );

    for loopback_peer in [lo4, lo6, lo_mapped] {
        let resp = send_dispatched_http_from(
            &state,
            loopback_peer,
            Some("GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "loopback peer {loopback_peer} must stay served while LAN pool is full: {resp}"
        );
    }

    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let lo_mcp = send_dispatched_http_from(
        &state,
        lo4,
        Some(&format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}",
            init_body.len()
        )),
    );
    assert!(
        lo_mcp.starts_with("HTTP/1.1 200 OK"),
        "loopback POST /mcp must stay served while LAN pool is full: {lo_mcp}"
    );
    assert!(lo_mcp.contains("Mcp-Session-Id: quire-"));

    // Wait briefly for the spawned loopback worker threads to drop their ConnGuards.
    let settle_deadline = Instant::now() + Duration::from_secs(2);
    while state.total_active_conns() > MAX_LAN_CONNS && Instant::now() < settle_deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(state.total_active_conns(), MAX_LAN_CONNS);

    // Loopback pool enforces its own dedicated MAX_LOOPBACK_CONNS cap independently of LAN slots.
    let mut lo_guards = Vec::new();
    for _ in 0..MAX_LOOPBACK_CONNS {
        lo_guards.push(
            state
                .try_acquire_conn(lo4)
                .expect("loopback slot within MAX_LOOPBACK_CONNS"),
        );
    }
    assert!(state.try_acquire_conn(lo4).is_none());
    assert!(state.try_acquire_conn(lo6).is_none());
    assert!(state.try_acquire_conn(lo_mapped).is_none());
    assert_eq!(
        state.total_active_conns(),
        MAX_LAN_CONNS + MAX_LOOPBACK_CONNS
    );

    // 3. Dropping guards releases all slots cleanly back to zero and frees per-IP buckets.
    drop(lo_guards);
    drop(lan_guards);
    assert_eq!(state.total_active_conns(), 0);
    {
        let recovered = state
            .try_acquire_conn(lan_a)
            .expect("LAN IP should acquire again after guards drop");
        assert_eq!(state.total_active_conns(), 1);
        drop(recovered);
    }
    assert_eq!(state.total_active_conns(), 0);

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn http_raw_socket_parser_strictness_and_length_required() {
    let (tmp_root, host) = temp_host("parser-strict");
    let shutdown_flag = Arc::new(AtomicBool::new(false));
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
            false,
            Arc::clone(&shutdown_flag),
            host,
        )
        .unwrap(),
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
        "/api/memory-profile",
        "/api/compile-limit",
        "/api/test-print",
        "/api/impose/preview",
        "/api/structure/toggle-exclude",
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

    // Sibling duplicate security headers: Authorization, Origin, and empty+value Host -> 400.
    let dup_auth = send_raw_http(
        &state,
        "GET /health HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nAuthorization: Bearer a\r\nAuthorization: Bearer b\r\n\r\n",
    );
    assert!(
        dup_auth.starts_with("HTTP/1.1 400 Bad Request"),
        "duplicate Authorization must return 400: {dup_auth}"
    );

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
            test_endpoints(false),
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
            "name": "local_assets",
            "arguments": {
                "action": "register_asset",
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
    export_project_archive(&Project::from_work(Work {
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
            test_endpoints(false),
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
    let outcome = with_session(
        &mut server_side,
        &state,
        &sid,
        &srv,
        None,
        |_server| -> u32 { std::panic::resume_unwind(Box::new("handler panic")) },
    );
    assert!(matches!(outcome, Ok(None)), "{outcome:?}");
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
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (mut server_side, _) = listener.accept().unwrap();
    let outcome = with_session(&mut server_side, &state, &ok_sid, &ok_srv, None, |server| {
        server.session.has_project()
    });
    assert_eq!(outcome, Ok(Some(false)));
    drop(server_side);
    let mut silent = String::new();
    client.read_to_string(&mut silent).unwrap();
    assert!(silent.is_empty(), "a successful call writes nothing itself");
    assert!(state.get_session(&ok_sid).is_some());

    // 2. Every route that touches a session applies the same policy to a poisoned lock.
    let routes = [
        ("POST", "/api/close", ""),
        ("POST", "/api/test-print", "{}"),
        ("POST", "/api/structure/toggle-exclude", r#"{"node_id":1}"#),
        ("POST", "/api/compile-limit", r#"{"max_pages":1200}"#),
        ("POST", "/api/memory-profile", r#"{"profile":"balanced"}"#),
        ("GET", "/api/asset?id=missing", ""),
        (
            "POST",
            "/mcp",
            r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#,
        ),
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

#[test]
fn lan_devices_cannot_write_host_state_through_mcp_but_the_host_machine_can() {
    let (tmp_root, host) = temp_host("lan-host-writes");
    let lan_state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );
    let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
    let (sid, srv) = lan_state.create_session().unwrap();
    srv.lock()
        .unwrap()
        .session
        .load_project_archive(&one_chapter_archive())
        .unwrap();

    let call = |remote: bool, name: &str, args: serde_json::Value| -> serde_json::Value {
        let body = serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        })
        .to_string();
        let (peer, host_hdr) = if remote {
            (Some(remote_peer), "192.168.1.10:7420")
        } else {
            (None, "127.0.0.1:7420")
        };
        let resp = send_raw_http_from(
            &lan_state,
            peer,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: {host_hdr}\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        );
        assert!(resp.starts_with("HTTP/1.1 200 OK"), "{resp}");
        let rpc: serde_json::Value =
            serde_json::from_str(resp.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        rpc["result"].clone()
    };
    let assert_refused = |result: &serde_json::Value, action: &str| {
        assert_eq!(result["isError"], true, "{action}: {result}");
        let structured = &result["_meta"]["quire_error"];
        assert_eq!(structured["code"], "forbidden", "{action}: {result}");
        assert_eq!(
            structured["message"],
            format!("{action} is restricted to the host machine in --lan mode."),
            "{action}: {result}"
        );
    };
    let save = serde_json::json!({ "action": "save", "project_id": "lan-book" });
    let delete = serde_json::json!({ "action": "delete", "project_id": "lan-book" });
    let limit = serde_json::json!({ "max_pages": 900 });

    // Another device on the LAN: writes are refused and nothing reaches the host disk.
    assert_refused(&call(true, "bookshelf", save.clone()), "bookshelf save");
    assert_refused(
        &call(true, "set_compile_limit", limit.clone()),
        "Compile-limit override",
    );
    assert!(host.bookshelf().list().is_empty());
    let listed = call(true, "bookshelf", serde_json::json!({ "action": "list" }));
    assert_eq!(listed["isError"], false, "reads stay allowed: {listed}");

    // The host machine on the same `--lan` server: the same writes succeed.
    let saved = call(false, "bookshelf", save);
    assert_eq!(saved["isError"], false, "{saved}");
    let limited = call(false, "set_compile_limit", limit);
    assert_eq!(limited["isError"], false, "{limited}");
    assert_eq!(host.bookshelf().list().len(), 1);

    // The LAN device can open what the host saved, but cannot delete it.
    let opened = call(
        true,
        "bookshelf",
        serde_json::json!({ "action": "open", "project_id": "lan-book" }),
    );
    assert_eq!(opened["isError"], false, "{opened}");
    assert_refused(&call(true, "bookshelf", delete.clone()), "bookshelf delete");
    assert_eq!(host.bookshelf().list().len(), 1);
    let deleted = call(false, "bookshelf", delete);
    assert_eq!(deleted["isError"], false, "{deleted}");
    assert!(host.bookshelf().list().is_empty());

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn upload_rejects_a_missing_or_unknown_session_before_reading_the_body() {
    let (tmp_root, host) = temp_host("upload-precheck");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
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
    let oversized = send_raw_http(
        &state,
        "POST /api/upload?filename=big.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 999999999\r\n\r\n",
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
            test_endpoints(false),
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
        let (stream, peer) = listener.accept().unwrap();
        handle_connection(stream, peer.ip(), &st).unwrap();
    });
    let mut client = TcpStream::connect(addr).unwrap();
    client.write_all(raw_req).unwrap();
    client.flush().unwrap();
    let mut resp = Vec::new();
    client.read_to_end(&mut resp).unwrap();
    srv_handle.join().unwrap();
    resp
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
            test_endpoints(false),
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
            test_endpoints(false),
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
fn lan_host_header_validation_rejects_public_domains_and_wrong_ports() {
    let (tmp_root, host) = temp_host("lan-host-header");
    let mut custom_lan_ep = test_endpoints(true);
    custom_lan_ep.lan_host = Some("bindery.corp.example".into());
    let lan_state = Arc::new(
        HttpAppState::new(
            custom_lan_ep,
            false,
            Arc::new(AtomicBool::new(false)),
            Arc::clone(&host),
        )
        .unwrap(),
    );

    // Reject arbitrary public domains, missing ports on non-80 servers, wrong ports, and public IPs.
    for bad_host in [
        "attacker.example:7420",
        "evil.com:7420",
        "attacker.example",
        "192.168.1.10",
        "127.0.0.1",
        "192.168.1.10:8080",
        "127.0.0.1:8080",
        "8.8.8.8:7420",
        "[2001:db8::1]:7420",
        "[evil]:7420",
        ".local:7420",
    ] {
        let resp = send_raw_http(
            &lan_state,
            &format!("GET /health HTTP/1.1\r\nHost: {bad_host}\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 403 Forbidden"),
            "expected 403 for Host={bad_host}, got: {resp}"
        );
    }

    // Accept loopback, RFC 1918, link-local, CGNAT, IPv6 ULA/link-local, local DNS suffixes,
    // single-label LAN hostnames, and the configured `endpoints.lan_host` on the matching port.
    for good_host in [
        "127.0.0.1:7420",
        "localhost:7420",
        "[::1]:7420",
        "10.0.0.5:7420",
        "172.16.0.9:7420",
        "192.168.1.10:7420",
        "169.254.10.5:7420",
        "100.64.0.1:7420",
        "[fd00::1]:7420",
        "[fe80::1]:7420",
        "studio.local:7420",
        "press.lan:7420",
        "shelf.home.arpa:7420",
        "bindery:7420",
        "bindery.corp.example:7420",
    ] {
        let resp = send_raw_http(
            &lan_state,
            &format!("GET /health HTTP/1.1\r\nHost: {good_host}\r\n\r\n"),
        );
        assert!(
            resp.starts_with("HTTP/1.1 200 OK"),
            "expected 200 for Host={good_host}, got: {resp}"
        );
    }

    // When listening on port 80, portless local hosts are accepted while public domains stay 403.
    let mut port80_ep = test_endpoints(true);
    port80_ep.port = 80;
    let port80_state = Arc::new(
        HttpAppState::new(port80_ep, false, Arc::new(AtomicBool::new(false)), host).unwrap(),
    );
    let ok_p80 = send_raw_http(
        &port80_state,
        "GET /health HTTP/1.1\r\nHost: 192.168.1.10\r\n\r\n",
    );
    assert!(ok_p80.starts_with("HTTP/1.1 200 OK"), "{ok_p80}");
    let bad_p80 = send_raw_http(
        &port80_state,
        "GET /health HTTP/1.1\r\nHost: attacker.example\r\n\r\n",
    );
    assert!(bad_p80.starts_with("HTTP/1.1 403 Forbidden"), "{bad_p80}");

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn api_close_closes_project_revokes_tokens_and_resets_session_to_idle_ttl() {
    let (tmp_root, host) = temp_host("api-close");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(false),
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
            test_endpoints(false),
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
            test_endpoints(false),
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
fn lan_session_pool_cannot_starve_loopback_clients() {
    let (tmp_root, host) = temp_host("lan-session-pool");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
            false,
            Arc::new(AtomicBool::new(false)),
            host,
        )
        .unwrap(),
    );
    let archive = one_chapter_archive();

    // Fill every LAN session slot with loaded projects.
    for _ in 0..MAX_LAN_SESSIONS {
        let (_sid, srv) = state
            .create_session_for_pool_at(SessionPool::Lan, Instant::now())
            .expect("LAN session");
        srv.lock()
            .unwrap()
            .session
            .load_project_archive(&archive)
            .unwrap();
    }
    assert!(matches!(
        state.create_session_for_pool_at(SessionPool::Lan, Instant::now()),
        Err(CreateSessionError::AtCapacity)
    ));

    // Loopback clients still get their own dedicated session pool cleanly through the router.
    let init_body = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#;
    let lan_overflow = send_raw_http_from(
        &state,
        Some("192.168.1.42".parse().unwrap()),
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}",
            init_body.len()
        ),
    );
    assert!(
        lan_overflow.starts_with("HTTP/1.1 503 Service Unavailable"),
        "remote LAN initialize past cap must fail with 503: {lan_overflow}"
    );
    let local_init = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{init_body}",
            init_body.len()
        ),
    );
    assert!(
        local_init.starts_with("HTTP/1.1 200 OK"),
        "loopback initialize must not be starved by full LAN pool: {local_init}"
    );
    assert!(local_init.contains("Mcp-Session-Id:"), "{local_init}");

    // Remote /api/info reports `can_write_host_library: false`; loopback reports `true`.
    let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
    let remote_info = send_raw_http_from(
        &state,
        Some(remote_peer),
        "GET /api/info HTTP/1.1\r\nHost: 192.168.1.10:7420\r\n\r\n",
    );
    assert!(
        remote_info.contains("\"can_write_host_library\":false"),
        "{remote_info}"
    );
    let local_info = send_raw_http(
        &state,
        "GET /api/info HTTP/1.1\r\nHost: 127.0.0.1:7420\r\n\r\n",
    );
    assert!(
        local_info.contains("\"can_write_host_library\":true"),
        "{local_info}"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

#[test]
fn body_memory_budget_bounds_concurrent_bodies_and_upload_errors_carry_structured_codes() {
    let (tmp_root, host) = temp_host("body-budget-and-upload");
    let state = Arc::new(
        HttpAppState::new(
            test_endpoints(true),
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
    assert_eq!(state.loopback_body_budget.in_use_bytes(), 0);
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

    let oversized = send_raw_http(
        &state,
        "POST /api/upload?filename=a.epub HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: 999999999\r\n\r\n",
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

    // Exhausting the LAN body budget blocks LAN peers with 503 `server_busy` while leaving
    // loopback requests completely unaffected (H1 pool isolation).
    let remote_peer: IpAddr = "192.168.1.42".parse().unwrap();
    assert!(
        state
            .lan_body_budget
            .try_reserve(super::parser::MAX_LAN_INFLIGHT_BODY_BYTES)
    );
    let mcp_body = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    let lan_busy = send_raw_http_from(
        &state,
        Some(remote_peer),
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 192.168.1.10:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{mcp_body}",
            mcp_body.len()
        ),
    );
    let local_ok_during_lan_full = send_raw_http(
        &state,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nMcp-Session-Id: {sid}\r\nContent-Length: {}\r\n\r\n{mcp_body}",
            mcp_body.len()
        ),
    );
    state
        .lan_body_budget
        .release(super::parser::MAX_LAN_INFLIGHT_BODY_BYTES);
    assert!(
        lan_busy.starts_with("HTTP/1.1 503 Service Unavailable"),
        "{lan_busy}"
    );
    assert!(lan_busy.contains("\"code\":\"server_busy\""), "{lan_busy}");
    assert!(
        local_ok_during_lan_full.starts_with("HTTP/1.1 200 OK"),
        "exhausted LAN body budget must never block loopback: {local_ok_during_lan_full}"
    );
    assert_eq!(state.lan_body_budget.in_use_bytes(), 0);
    assert_eq!(state.loopback_body_budget.in_use_bytes(), 0);

    // If a session is evicted mid-upload, handle_upload returns 404 session_expired and cleans
    // up the temporary file on disk instead of leaving an orphan.
    let (evicted_sid, _) = state.create_session().unwrap();
    let files_before: usize = fs::read_dir(state.files.root_dir()).unwrap().count();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let state_bg = Arc::clone(&state);
    let server_thread = std::thread::spawn(move || {
        let (stream, peer) = listener.accept().unwrap();
        let _ = handle_connection(stream, peer.ip(), &state_bg);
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
    let bad_preview_body = r#"{"spec":{"creep_mode":123},"query":{}}"#;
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

    let _ = fs::remove_dir_all(&tmp_root);
}
