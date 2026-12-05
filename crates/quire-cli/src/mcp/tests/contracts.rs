use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use quire_core::archive::export_project_archive;
use quire_core::model::{
    AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};

use crate::files::FileStore;
use crate::host::{HostPeer, HostWritePolicy};
use crate::mcp::{HttpContext, McpServer};

use super::{encode_base64, temp_mcp_host};

const ORNAMENT_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8"/></svg>"#;

const LOOPBACK_ONLY: HostPeer = HostPeer {
    lan_enabled: false,
    is_loopback: true,
};
const LAN_HOST_MACHINE: HostPeer = HostPeer {
    lan_enabled: true,
    is_loopback: true,
};
const LAN_REMOTE: HostPeer = HostPeer {
    lan_enabled: true,
    is_loopback: false,
};

fn sample_archive(title: &str) -> Vec<u8> {
    let work = Work {
        metadata: WorkMetadata {
            title: title.into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "A paragraph of body text. ".repeat(12),
            )])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    export_project_archive(&Project::from_work(work)).unwrap()
}

fn http_ctx(files: &Arc<FileStore>, peer: HostPeer) -> HttpContext {
    HttpContext {
        base_url: "http://192.168.1.10:7420".into(),
        session_id: "quire-test".into(),
        files: Arc::clone(files),
        peer,
    }
}

fn bundled_font() -> Vec<u8> {
    fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .expect("bundled regular font")
}

/// Sends one `tools/call` through the JSON-RPC entry point and returns the `result` object.
fn call(srv: &mut McpServer, name: &str, args: Value, ctx: Option<&HttpContext>) -> Value {
    let req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    let resp = srv
        .handle_message(&req.to_string(), ctx)
        .expect("tools/call always answers");
    assert!(
        resp.get("error").is_none(),
        "{name} returned a protocol error: {resp}"
    );
    resp["result"].clone()
}

/// Asserts the error contract: `isError`, a text block, and `_meta.quire_error` whose message
/// is that same text. Returns the structured error.
fn assert_structured_error(result: &Value, context: &str) -> Value {
    assert_eq!(result["isError"], true, "{context}: expected an error");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{context}: missing error text: {result}"));
    let structured = &result["_meta"]["quire_error"];
    assert!(
        structured["code"].as_str().is_some_and(|c| !c.is_empty()),
        "{context}: missing _meta.quire_error.code: {result}"
    );
    assert_eq!(
        structured["message"], text,
        "{context}: structured message must match the text block"
    );
    structured.clone()
}

#[test]
fn host_write_policy_truth_table() {
    for (peer, host_machine, disabled) in [
        (LOOPBACK_ONLY, true, true),
        (LAN_HOST_MACHINE, true, false),
        (LAN_REMOTE, false, false),
    ] {
        assert_eq!(
            peer.allows(HostWritePolicy::HostMachineUnderLan),
            host_machine,
            "{peer:?}"
        );
        assert_eq!(
            peer.allows(HostWritePolicy::DisabledUnderLan),
            disabled,
            "{peer:?}"
        );
    }
}

#[test]
fn host_persistent_writes_are_host_machine_only_under_lan() {
    let (tmp, host) = temp_mcp_host("lan-gate");
    let files = Arc::new(FileStore::new().unwrap());
    let remote = http_ctx(&files, LAN_REMOTE);
    let local = http_ctx(&files, LAN_HOST_MACHINE);
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Gate Book"))
        .unwrap();

    let font_b64 = encode_base64(&bundled_font());
    let svg_b64 = encode_base64(ORNAMENT_SVG);
    let writes = || {
        vec![
            (
                "bookshelf",
                json!({ "action": "save", "project_id": "gate-book" }),
            ),
            (
                "local_assets",
                json!({
                    "action": "register_font",
                    "base64_data": font_b64,
                    "filename": "Gate-Regular.ttf"
                }),
            ),
            (
                "local_assets",
                json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "gate-fleuron",
                    "base64_data": svg_b64,
                    "filename": "fleuron.svg"
                }),
            ),
            ("set_compile_limit", json!({ "max_pages": 900 })),
            (
                "local_assets",
                json!({
                    "action": "remove",
                    "category": "ornaments",
                    "asset_id": "gate-fleuron"
                }),
            ),
            (
                "bookshelf",
                json!({ "action": "delete", "project_id": "gate-book" }),
            ),
        ]
    };

    // 1. Another LAN device: every host-persistent write is refused with a structured error.
    for (tool, args) in writes() {
        let context = format!("remote {tool} {}", args["action"]);
        let result = call(&mut srv, tool, args, Some(&remote));
        let structured = assert_structured_error(&result, &context);
        assert_eq!(structured["code"], "forbidden", "{context}");
        assert!(
            structured["message"]
                .as_str()
                .unwrap()
                .contains("restricted to the host machine in --lan mode"),
            "{context}: {structured}"
        );
    }
    let listing = call(
        &mut srv,
        "local_assets",
        json!({ "action": "list" }),
        Some(&remote),
    );
    assert_eq!(listing["isError"], false, "remote list stays allowed");
    let listing: Value = serde_json::from_str(listing["content"][0]["text"].as_str().unwrap())
        .expect("list payload");
    assert_eq!(listing["library"]["fonts"], json!([]));
    assert_eq!(listing["library"]["ornaments"], json!([]));
    let shelf = srv
        .dispatch_tool("bookshelf", &json!({ "action": "list" }), Some(&remote))
        .expect("remote bookshelf list stays allowed");
    assert_eq!(shelf["projects"], json!([]), "refused save wrote nothing");

    // 2. The host machine, on the same `--lan` server: the same writes succeed. Reads from
    //    the remote device see what the host wrote.
    for (tool, args) in writes() {
        let is_shelf_delete = tool == "bookshelf" && args["action"] == "delete";
        if is_shelf_delete {
            let shelf = srv
                .dispatch_tool("bookshelf", &json!({ "action": "list" }), Some(&remote))
                .unwrap();
            assert_eq!(shelf["projects"][0]["project_id"], "gate-book");
            srv.dispatch_tool(
                "bookshelf",
                &json!({ "action": "open", "project_id": "gate-book" }),
                Some(&remote),
            )
            .expect("remote bookshelf open stays allowed");
        }
        let context = format!("host machine {tool} {}", args["action"]);
        srv.dispatch_tool(tool, &args, Some(&local))
            .unwrap_or_else(|e| panic!("{context} must succeed: {e:?}"));
    }
    let shelf = srv
        .dispatch_tool("bookshelf", &json!({ "action": "list" }), Some(&local))
        .unwrap();
    assert_eq!(
        shelf["projects"],
        json!([]),
        "host delete removed the project"
    );

    // 3. Stdio has no network peer and a loopback-only server has no LAN: both may write.
    srv.dispatch_tool("set_compile_limit", &json!({ "max_pages": 800 }), None)
        .expect("stdio set_compile_limit");
    srv.dispatch_tool(
        "set_compile_limit",
        &json!({ "max_pages": 700 }),
        Some(&http_ctx(&files, LOOPBACK_ONLY)),
    )
    .expect("loopback-only server set_compile_limit");

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn binary_inputs_follow_one_source_policy_in_every_tool() {
    let (tmp, host) = temp_mcp_host("input-parity");
    fs::create_dir_all(&tmp).unwrap();
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files, LOOPBACK_ONLY);
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Parity Book"))
        .unwrap();
    let svg_b64 = encode_base64(ORNAMENT_SVG);
    let disk_svg = tmp.join("on-disk.svg");
    fs::write(&disk_svg, ORNAMENT_SVG).unwrap();
    let disk_path = disk_svg.to_str().unwrap();

    // 1. Stdio accepts `base64_data` for the local library, like every other binary tool.
    let asset = srv
        .dispatch_tool(
            "local_assets",
            &json!({
                "action": "register_asset",
                "category": "ornaments",
                "asset_id": "inline-fleuron",
                "base64_data": svg_b64,
                "filename": "fleuron.svg"
            }),
            None,
        )
        .expect("stdio register_asset via base64_data");
    assert_eq!(asset["asset_id"], "inline-fleuron");
    assert!(
        asset["saved_path"].is_string(),
        "stdio reports the saved path"
    );
    let font = srv
        .dispatch_tool(
            "local_assets",
            &json!({
                "action": "register_font",
                "base64_data": encode_base64(&bundled_font()),
                "filename": "Inline-Regular.ttf"
            }),
            None,
        )
        .expect("stdio register_font via base64_data");
    assert_eq!(font["filename"], "Inline-Regular.ttf");
    assert!(font["saved_path"].is_string());
    // A stdio `path` still works and goes through the same resolver.
    srv.dispatch_tool(
        "local_assets",
        &json!({
            "action": "register_asset",
            "category": "ornaments",
            "asset_id": "disk-fleuron",
            "path": disk_path
        }),
        None,
    )
    .expect("stdio register_asset via path");
    let listing = srv
        .dispatch_tool("local_assets", &json!({ "action": "list" }), None)
        .unwrap();
    assert_eq!(
        listing["library"]["ornaments"]
            .as_array()
            .map_or(0, Vec::len),
        2,
        "{listing}"
    );

    // 2. More than one source is refused by every tool that takes binary input.
    let two_sources = |extra: Value| {
        let mut args = json!({ "path": disk_path, "base64_data": svg_b64 });
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        args
    };
    for (tool, args) in [
        ("import_source", two_sources(json!({}))),
        ("project_archive", two_sources(json!({ "action": "load" }))),
        (
            "replace_book_asset",
            two_sources(json!({ "asset_id": "img-1" })),
        ),
        (
            "local_assets",
            two_sources(json!({ "action": "register_font" })),
        ),
        (
            "local_assets",
            two_sources(json!({
                "action": "register_asset",
                "category": "ornaments",
                "asset_id": "twice"
            })),
        ),
    ] {
        let err = srv
            .dispatch_tool(tool, &args, None)
            .expect_err("two input sources must be refused");
        assert!(
            err.contains("conflicting input sources (path, base64_data)"),
            "{tool}: {err:?}"
        );
    }

    // 3. Over HTTP a `path` is refused even when a valid source comes with it.
    let (upload_id, _) = files
        .put(
            &http.session_id,
            "fleuron.svg",
            "image/svg+xml",
            ORNAMENT_SVG,
        )
        .unwrap();
    for with in [
        json!({ "upload_id": upload_id }),
        json!({ "base64_data": svg_b64 }),
        json!({}),
    ] {
        let path_plus = |extra: Value| {
            let mut args = with.clone();
            args["path"] = json!("/etc/passwd");
            for (k, v) in extra.as_object().unwrap() {
                args[k] = v.clone();
            }
            args
        };
        for (tool, args) in [
            ("import_source", path_plus(json!({}))),
            ("project_archive", path_plus(json!({ "action": "load" }))),
            (
                "replace_book_asset",
                path_plus(json!({ "asset_id": "img-1" })),
            ),
            (
                "local_assets",
                path_plus(json!({ "action": "register_font" })),
            ),
            (
                "local_assets",
                path_plus(json!({
                    "action": "register_asset",
                    "category": "ornaments",
                    "asset_id": "over-http"
                })),
            ),
        ] {
            let err = srv
                .dispatch_tool(tool, &args, Some(&http))
                .expect_err("path over HTTP must be refused");
            assert!(err.contains("disabled over HTTP"), "{tool}: {err:?}");
        }
    }
    assert!(
        srv.session.has_project(),
        "refused inputs must not replace the open project"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn every_tool_error_carries_meta_quire_error() {
    let (tmp, host) = temp_mcp_host("error-contract");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files, LOOPBACK_ONLY);
    let remote = http_ctx(&files, LAN_REMOTE);
    let mut srv = McpServer::with_host(host, false);
    let missing_file = tmp.join("absent").join("book.epub");
    let missing_path = missing_file.to_str().unwrap();

    // One case per origin of a tool error: argument validation, typed session errors, and the
    // plain-string failures of the bookshelf, asset library, file store, and filesystem.
    let cases: Vec<(&str, Value, Option<&HttpContext>, &str)> = vec![
        ("no_such_tool", json!({}), None, "invalid_input"),
        (
            "import_source",
            json!({ "bogus": true }),
            None,
            "invalid_input",
        ),
        ("import_source", json!({}), None, "invalid_input"),
        (
            "import_source",
            json!({ "base64_data": "AA=A" }),
            None,
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "base64_data": "AAAAA" }),
            None,
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "upload_id": "tok" }),
            None,
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "upload_id": "unknown-token" }),
            Some(&http),
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "path": missing_path }),
            None,
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "path": "/etc/passwd" }),
            Some(&http),
            "invalid_input",
        ),
        (
            "import_source",
            json!({ "base64_data": encode_base64(b"not a book") }),
            None,
            "invalid_input",
        ),
        ("redo", json!({}), None, "no_project"),
        (
            "project_archive",
            json!({ "action": "save", "path": missing_path }),
            None,
            "no_project",
        ),
        ("bookshelf", json!({ "action": "save" }), None, "no_project"),
        (
            "bookshelf",
            json!({ "action": "open", "project_id": "nowhere" }),
            None,
            "invalid_input",
        ),
        (
            "bookshelf",
            json!({ "action": "delete", "project_id": "../escape" }),
            None,
            "invalid_input",
        ),
        (
            "bookshelf",
            json!({ "action": "list", "label": "x" }),
            None,
            "invalid_input",
        ),
        (
            "local_assets",
            json!({ "action": "remove", "category": "ornaments", "asset_id": "../escape" }),
            None,
            "invalid_input",
        ),
        (
            "local_assets",
            json!({ "action": "register_font", "base64_data": "QUFB" }),
            None,
            "invalid_input",
        ),
        (
            "set_compile_limit",
            json!({ "max_pages": 10 }),
            Some(&remote),
            "forbidden",
        ),
        (
            "export_test_print",
            json!({ "output_path": "/tmp/x.pdf" }),
            Some(&http),
            "invalid_input",
        ),
    ];
    for (tool, args, ctx, code) in cases {
        let context = format!("{tool} {args}");
        let result = call(&mut srv, tool, args, ctx);
        let structured = assert_structured_error(&result, &context);
        assert_eq!(structured["code"], code, "{context}: {structured}");
    }

    // Arguments that are not an object fail before dispatch, with the same contract.
    let resp = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"undo","arguments":[1]}}"#,
            None,
        )
        .unwrap();
    assert_structured_error(&resp["result"], "non-object arguments");

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn compile_book_download_is_named_after_the_volume_trim_size() {
    let (tmp, host) = temp_mcp_host("trim-name");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files, LOOPBACK_ONLY);
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Trim Name"))
        .unwrap();

    let compiled_name = |srv: &mut McpServer| {
        let out = srv
            .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http))
            .expect("compile_book over HTTP");
        let token = out["reading_pdf_download_url"]
            .as_str()
            .and_then(|url| url.rsplit('/').next())
            .expect("reading_pdf_download_url")
            .to_string();
        files
            .get_for_session(&token, &http.session_id)
            .expect("stored reading PDF")
            .filename
    };
    let a5_name = compiled_name(&mut srv);
    assert!(a5_name.ends_with("-reading-a5.pdf"), "{a5_name}");

    srv.dispatch_tool(
        "set_typography",
        &json!({
            "volume_id": 1,
            "patch": { "trim_width_mm": 152.4, "trim_height_mm": 228.6 }
        }),
        None,
    )
    .expect("set trade trim");
    let trade_name = compiled_name(&mut srv);
    assert!(
        trade_name.ends_with("-reading-152x229mm.pdf"),
        "{trade_name}"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn stdio_panic_resets_session_and_returns_structured_internal_error() {
    let (tmp, host) = temp_mcp_host("stdio-panic-reset");
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Torn Book"))
        .unwrap();

    // Before the panic, the project is live and inspect_structure succeeds.
    let before = call(&mut srv, "inspect_structure", json!({}), None);
    assert_eq!(before["isError"], false, "{before}");

    // A panicking stdio tool call is caught so the process stays alive, resets the session so
    // torn project state is dropped, and returns JSON-RPC -32603 carrying `_meta.quire_error`.
    let resp = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":88,"method":"tools/call","params":{"name":"__test_panic","arguments":{}}}"#,
            None,
        )
        .expect("panic reply");
    assert_eq!(resp["id"], 88);
    assert_eq!(resp["error"]["code"], -32603);
    assert_eq!(resp["_meta"]["quire_error"]["code"], "internal");
    assert_eq!(resp["error"]["data"]["quire_error"]["code"], "internal");
    assert_eq!(
        resp["_meta"]["quire_error"]["message"],
        resp["error"]["message"]
    );
    assert!(
        resp["error"]["message"]
            .as_str()
            .unwrap()
            .contains("simulated tool panic"),
        "{resp}"
    );

    // Torn project state is completely gone: inspect_structure now fails with `no_project`.
    let after = call(&mut srv, "inspect_structure", json!({}), None);
    let structured = assert_structured_error(&after, "post-panic inspect_structure");
    assert_eq!(structured["code"], "no_project", "{structured}");
    assert!(!srv.session.has_project());

    // The reset server remains healthy for subsequent work.
    srv.session
        .load_project_archive(&sample_archive("Fresh Book"))
        .unwrap();
    let fresh = call(&mut srv, "inspect_structure", json!({}), None);
    assert_eq!(fresh["isError"], false, "{fresh}");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn oversize_error_forwards_structured_details_in_meta_quire_error() {
    let (tmp, host) = temp_mcp_host("oversize-meta");
    let mut srv = McpServer::with_host(host, false);

    // 320 tiny chapters with recto starts exceed LowMemory's 500-page compile guard (~640 est.
    // pages) in milliseconds without allocating a huge text payload.
    let chapters: Vec<LiteraryNode> = (1..=320u32)
        .map(|i| LiteraryNode {
            id: NodeId(i),
            kind: NodeKind::Chapter,
            title: format!("Chapter {i}"),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Short chapter text.".into(),
            )])],
            children: Vec::new(),
        })
        .collect();
    let long_work = Work {
        metadata: WorkMetadata {
            title: "Thick Tome".into(),
            ..Default::default()
        },
        tree: chapters,
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(long_work)).unwrap();
    srv.session.load_project_archive(&archive).unwrap();

    let prof = call(
        &mut srv,
        "set_memory_profile",
        json!({ "profile": "low_memory" }),
        None,
    );
    assert_eq!(prof["isError"], false, "{prof}");

    let compiled = call(&mut srv, "compile_book", json!({ "volume_id": 1 }), None);
    let structured = assert_structured_error(&compiled, "oversize compile_book");
    assert_eq!(structured["code"], "volume_too_large", "{structured}");
    let oversize = &structured["oversize"];
    assert_eq!(oversize["volume_id"], 1, "{structured}");
    assert_eq!(oversize["max_pages"], 500, "{structured}");
    assert!(
        oversize["estimated_pages"].as_u64().unwrap_or(0) > 500,
        "{structured}"
    );
    assert!(oversize["words"].as_u64().unwrap_or(0) > 0, "{structured}");
    assert!(
        oversize["max_words"].as_u64().unwrap_or(0) > 0,
        "{structured}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn host_io_failures_map_to_io_error_code() {
    let (tmp, host) = temp_mcp_host("host-io-error");
    fs::create_dir_all(&tmp).unwrap();
    // Place regular files where `bookshelf/` and `assets/ornaments/` directories would be created
    // so `fs::create_dir_all` fails deterministically with a host filesystem I/O error.
    fs::write(tmp.join("bookshelf"), b"blocker").unwrap();
    fs::create_dir_all(tmp.join("assets")).unwrap();
    fs::write(tmp.join("assets").join("ornaments"), b"blocker").unwrap();

    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("IO Error Book"))
        .unwrap();

    let shelf_err = call(
        &mut srv,
        "bookshelf",
        json!({ "action": "save", "project_id": "io-book" }),
        None,
    );
    let shelf_structured = assert_structured_error(&shelf_err, "bookshelf I/O failure");
    assert_eq!(shelf_structured["code"], "io_error", "{shelf_structured}");

    let asset_err = call(
        &mut srv,
        "local_assets",
        json!({
            "action": "register_asset",
            "category": "ornaments",
            "asset_id": "blocked-orn",
            "base64_data": encode_base64(ORNAMENT_SVG),
            "filename": "orn.svg"
        }),
        None,
    );
    let asset_structured = assert_structured_error(&asset_err, "local_assets I/O failure");
    assert_eq!(asset_structured["code"], "io_error", "{asset_structured}");

    // Writing a project archive to a directory path fails with an I/O error, not invalid_input.
    let dir_target = tmp.join("existing-dir");
    fs::create_dir_all(&dir_target).unwrap();
    let archive_err = call(
        &mut srv,
        "project_archive",
        json!({ "action": "save", "path": dir_target.to_str().unwrap() }),
        None,
    );
    let archive_structured = assert_structured_error(&archive_err, "project_archive write I/O");
    assert_eq!(
        archive_structured["code"], "io_error",
        "{archive_structured}"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_set_imposition_auto_creep_and_embedded_asset_conflict_code() {
    let (tmp, host) = temp_mcp_host("auto-creep-and-asset-exists");
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Creep & Asset Book"))
        .unwrap();

    // `set_imposition` with `creep_mode: "auto"` derives `effective_creep_mm` from caliper & plan.
    let imp_res = call(
        &mut srv,
        "set_imposition",
        json!({
            "volume_id": 1,
            "patch": {
                "format": "octavo",
                "sheets_per_signature": 4,
                "paper_caliper_mm": 0.2,
                "creep_mode": "auto"
            }
        }),
        None,
    );
    assert_eq!(imp_res["isError"], false, "{imp_res}");
    let imp_body: Value = serde_json::from_str(imp_res["content"][0]["text"].as_str().unwrap())
        .expect("parse set_imposition result");
    assert_eq!(imp_body["imposition"]["creep_mode"], "auto");
    let eff = imp_body["imposition_summary"]["effective_creep_mm"]
        .as_f64()
        .unwrap_or(0.0);
    assert!(
        eff > 0.0,
        "expected positive auto effective_creep_mm: {imp_body}"
    );

    // Registering a craft asset whose ID already exists in the open book fails with `asset_exists`
    // until `overwrite: true`.
    srv.session
        .add_custom_asset("init-a", "image/svg+xml", ORNAMENT_SVG.to_vec())
        .unwrap();
    let conflict = call(
        &mut srv,
        "local_assets",
        json!({
            "action": "register_asset",
            "category": "initials",
            "asset_id": "init-a",
            "base64_data": encode_base64(ORNAMENT_SVG),
            "filename": "A.svg",
            "overwrite": false
        }),
        None,
    );
    let conflict_structured = assert_structured_error(&conflict, "embedded asset conflict");
    assert_eq!(
        conflict_structured["code"], "asset_exists",
        "{conflict_structured}"
    );

    let ok_overwrite = call(
        &mut srv,
        "local_assets",
        json!({
            "action": "register_asset",
            "category": "initials",
            "asset_id": "init-a",
            "base64_data": encode_base64(ORNAMENT_SVG),
            "filename": "A.svg",
            "overwrite": true
        }),
        None,
    );
    assert_eq!(ok_overwrite["isError"], false, "{ok_overwrite}");

    // Out-of-range `signature_index` (both 0 and > num_sigs) carries `invalid_input` in MCP `_meta.quire_error`.
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files, LOOPBACK_ONLY);
    for bad_sig in [0u64, 99u64] {
        let bad_sig_res = call(
            &mut srv,
            "impose_pdf",
            json!({ "volume_id": 1, "signature_index": bad_sig }),
            Some(&http),
        );
        let structured =
            assert_structured_error(&bad_sig_res, &format!("signature_index={bad_sig}"));
        assert_eq!(structured["code"], "invalid_input", "{structured}");
    }

    // `inspect_structure` exposes `structured_import_warnings` / `structured_warnings` alongside raw strings.
    let inspect_res = call(&mut srv, "inspect_structure", json!({}), None);
    assert_eq!(inspect_res["isError"], false, "{inspect_res}");
    let inspect_body: Value =
        serde_json::from_str(inspect_res["content"][0]["text"].as_str().unwrap())
            .expect("parse inspect_structure");
    assert_eq!(inspect_body["title"], "Creep & Asset Book");

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}
