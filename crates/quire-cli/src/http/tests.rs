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

use super::ServerEndpoints;
use super::parser::{percent_decode, prefers_json_over_html};
use super::router::handle_connection;
use super::security::is_loopback_peer;
use super::session_table::{
    CreateSessionError, HttpAppState, IDLE_LOADED_EVICT_AFTER, MAX_ACTIVE_SESSIONS,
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
    for _ in 0..MAX_ACTIVE_SESSIONS {
        let (sid, _) = state.create_session().ok().expect("empty session");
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

    // 1. Missing theme.css -> 204 No Content.
    let no_theme = send_raw_http(
        &state,
        "GET /api/theme.css HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
    );
    assert!(no_theme.starts_with("HTTP/1.1 204 No Content"));

    // 2. Present theme.css -> 200 OK with text/css body.
    fs::create_dir_all(&tmp_root).unwrap();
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
            "POST /api/upload?filename=star.svg HTTP/1.1\r\nHost: 127.0.0.1:7420\r\nContent-Length: {}\r\n\r\n{svg}",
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
    assert_eq!(
        srv_b.lock().unwrap().session.custom_asset_ids(),
        vec!["star-orn"]
    );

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
    assert!(srv_b.lock().unwrap().session.custom_asset_ids().is_empty());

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

    let _ = fs::remove_dir_all(&tmp_root);
}
