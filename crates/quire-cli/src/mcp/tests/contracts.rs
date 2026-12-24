use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use quire_core::archive::export_project_archive;
use quire_core::model::{
    AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};

use crate::files::FileStore;
use crate::host::HostServices;
use crate::mcp::{HttpContext, McpServer};

use super::{encode_base64, temp_mcp_host};

const ORNAMENT_SVG: &[u8] =
    br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8"/></svg>"#;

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

fn http_ctx(files: &Arc<FileStore>) -> HttpContext {
    HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: Arc::clone(files),
        skip_file_output: false,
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

/// The JSON a tool answers with, from its text block.
fn tool_json(result: &Value) -> Value {
    assert_eq!(result["isError"], false, "{result}");
    serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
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
fn bookshelf_keeps_core_errors_for_both_save_and_open() {
    let (tmp, host) = temp_mcp_host("bookshelf-errors");
    let mut server = McpServer::with_host(host, false);
    let missing = call(&mut server, "save_to_bookshelf", json!({}), None);
    assert_eq!(
        assert_structured_error(&missing, "empty save")["code"],
        "no_project"
    );

    server
        .session
        .load_project_archive(&sample_archive("Book"))
        .unwrap();
    let book = server
        .dispatch_tool("save_to_bookshelf", &json!({}), None)
        .unwrap();
    let id = book["project_id"].as_str().unwrap();
    let bad = b"not an archive";
    fs::write(tmp.join("bookshelf").join(id).join("current.quire"), bad).unwrap();
    let direct = server
        .session
        .load_project_archive(bad)
        .unwrap_err()
        .to_structured();
    let failed = call(
        &mut server,
        "open_from_bookshelf",
        json!({
            "project_id": id, "book_key": book["book_key"],
        }),
        None,
    );
    let error = assert_structured_error(&failed, "corrupt book");
    assert_eq!(error["code"], json!(direct.code));
    assert_eq!(error["reason"], json!(direct.reason));
    fs::remove_dir_all(tmp).unwrap();
}

#[test]
fn bookshelf_slug_reuse_cannot_redirect_an_open_book_or_a_listed_action() {
    let (tmp, host) = temp_mcp_host("bookshelf-identity");
    let mut writer = McpServer::with_host(host.clone(), false);
    let mut reader = McpServer::with_host(host.clone(), false);
    let mut other = McpServer::with_host(host.clone(), false);
    writer
        .session
        .load_project_archive(&sample_archive("Book"))
        .unwrap();
    let save = |srv: &mut McpServer| {
        srv.dispatch_tool("save_to_bookshelf", &json!({}), None)
            .unwrap()
    };
    let first = save(&mut writer);
    let id = &first["project_id"];
    assert!(
        first["book_key"]
            .as_str()
            .is_some_and(|key| !key.is_empty())
    );
    let selected = json!({"project_id": id, "book_key": first["book_key"]});
    reader
        .dispatch_tool("open_from_bookshelf", &selected, None)
        .unwrap();
    assert_eq!(save(&mut reader)["book_key"], first["book_key"]);

    other
        .dispatch_tool("delete_from_bookshelf", &selected, None)
        .unwrap();
    let missing = call(&mut writer, "save_to_bookshelf", json!({}), None);
    assert_eq!(
        assert_structured_error(&missing, "missing book")["code"],
        "bookshelf_changed"
    );
    assert!(host.bookshelf().list().unwrap().is_empty());

    // Reuse the same slug, title and archive to exclude content- or timestamp-based identity.
    other
        .session
        .load_project_archive(&sample_archive("Book"))
        .unwrap();
    let replacement = save(&mut other);
    assert_eq!(replacement["project_id"], *id);
    assert_ne!(replacement["book_key"], first["book_key"]);
    for srv in [&mut writer, &mut reader] {
        srv.session
            .edit_block(NodeId(1), 0, "Old book revision".into())
            .unwrap();
        for (name, args) in [
            ("open_from_bookshelf", selected.clone()),
            ("delete_from_bookshelf", selected.clone()),
            ("open_from_bookshelf", json!({"project_id": id})),
            ("delete_from_bookshelf", json!({"project_id": id})),
            ("save_to_bookshelf", json!({})),
            ("save_to_bookshelf", json!({"project_id":id})),
        ] {
            let failure = call(srv, name, args, None);
            assert_eq!(
                assert_structured_error(&failure, name)["code"],
                "bookshelf_changed"
            );
        }
    }
    let listed = host.bookshelf().list().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].book_key, replacement["book_key"]);
    assert!(listed[0].checkpoints.is_empty());
    writer
        .dispatch_tool(
            "load_project_archive",
            &json!({"base64_data": encode_base64(&sample_archive("Book"))}),
            None,
        )
        .unwrap();
    assert_ne!(save(&mut writer)["project_id"], *id);
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn a_named_save_can_only_create_a_book_or_update_the_open_book() {
    let (tmp, host) = temp_mcp_host("bookshelf-named-save");
    let mut owner = McpServer::with_host(host.clone(), false);
    let mut other = McpServer::with_host(host.clone(), false);
    for srv in [&mut owner, &mut other] {
        srv.session
            .load_project_archive(&sample_archive("Book"))
            .unwrap();
    }
    let target = json!({"project_id":"book"});
    let first = owner
        .dispatch_tool("save_to_bookshelf", &target, None)
        .unwrap();
    let current = host.bookshelf().read_archive("book", None, None).unwrap();

    let assert_occupied = |caller: &mut McpServer, expected_slug: &str| {
        let failure = call(
            caller,
            "save_to_bookshelf",
            json!({"project_id":"book", "label":"draft"}),
            None,
        );
        assert_eq!(
            assert_structured_error(&failure, "occupied slug")["code"],
            "bookshelf_changed"
        );
        let copy = caller
            .dispatch_tool("save_to_bookshelf", &json!({}), None)
            .unwrap();
        assert_ne!(copy["book_key"], first["book_key"]);
        assert_eq!(copy["project_id"], expected_slug);
    };
    // Even identical bytes cannot bind a different session to a book by guessing its slug.
    assert_occupied(&mut other, "book-2");
    other
        .session
        .edit_block(NodeId(1), 0, "Different manuscript".into())
        .unwrap();
    other
        .dispatch_tool(
            "save_to_bookshelf",
            &json!({"project_id":"named-copy"}),
            None,
        )
        .unwrap();
    assert_occupied(&mut other, "named-copy");
    assert_eq!(
        host.bookshelf().read_archive("book", None, None).unwrap(),
        current
    );
    assert_eq!(
        owner
            .dispatch_tool("save_to_bookshelf", &target, None)
            .unwrap()["checkpoints"],
        json!([])
    );

    // A confirmation made before the attempted overwrite still targets the original book.
    owner
        .dispatch_tool(
            "delete_from_bookshelf",
            &json!({"project_id":"book", "book_key":first["book_key"]}),
            None,
        )
        .unwrap();
    let listed = host.bookshelf().list().unwrap();
    assert_eq!(listed.len(), 2);
    assert!(listed.iter().all(|book| book.book_key != first["book_key"]));
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn bookshelf_saves_preserve_other_sessions_edits_until_reopened() {
    for independent_host in [true, false] {
        let (tmp, host) = temp_mcp_host("bookshelf-version");
        let mut writer = McpServer::with_host(host.clone(), false);
        let other_host = if independent_host {
            Arc::new(HostServices::with_data_root(tmp.clone()))
        } else {
            host.clone()
        };
        let mut other = McpServer::with_host(other_host, false);
        writer
            .session
            .load_project_archive(&sample_archive("Book"))
            .unwrap();
        let selected = json!({"project_id":"book"});
        writer
            .dispatch_tool("save_to_bookshelf", &selected, None)
            .unwrap();
        other
            .dispatch_tool("open_from_bookshelf", &selected, None)
            .unwrap();

        for (server, text) in [(&mut writer, "Saved edit"), (&mut other, "Local edit")] {
            server
                .session
                .edit_block(NodeId(1), 0, text.into())
                .unwrap();
        }
        let saved = writer
            .dispatch_tool("save_to_bookshelf", &json!({}), None)
            .unwrap();
        let current = host.bookshelf().read_archive("book", None, None).unwrap();
        for args in [json!({}), json!({"project_id":"book", "label":"draft"})] {
            let failed = call(&mut other, "save_to_bookshelf", args, None);
            assert_eq!(
                host.bookshelf().read_archive("book", None, None).unwrap(),
                current,
                "a stale save overwrote the other session's edits"
            );
            assert_eq!(
                assert_structured_error(&failed, "stale save")["code"],
                "bookshelf_changed"
            );
        }
        assert_eq!(
            other.session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0].text,
            "Local edit"
        );
        let listed = other
            .dispatch_tool("list_bookshelf", &json!({}), None)
            .unwrap();
        assert_eq!(listed["projects"][0], saved);

        // Restoring an older checkpoint intentionally replaces the current version.
        let checkpoint = json!({"project_id":"book", "checkpoint": saved["checkpoints"][0]});
        other
            .dispatch_tool("open_from_bookshelf", &checkpoint, None)
            .unwrap();
        other
            .dispatch_tool("save_to_bookshelf", &json!({}), None)
            .unwrap();
        writer
            .dispatch_tool("open_from_bookshelf", &selected, None)
            .unwrap();
        assert_ne!(
            writer.session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0].text,
            "Saved edit"
        );
        let _ = fs::remove_dir_all(tmp);
    }
}

#[test]
fn pre_key_bookshelf_entries_keep_their_identity_on_first_save() {
    let (tmp, host) = temp_mcp_host("bookshelf-legacy");
    let mut srv = McpServer::with_host(host.clone(), false);
    srv.session
        .load_project_archive(&sample_archive("Book"))
        .unwrap();
    let mut entry = srv
        .dispatch_tool("save_to_bookshelf", &json!({"project_id": "book"}), None)
        .unwrap();
    entry.as_object_mut().unwrap().remove("book_key");
    let path = tmp.join("bookshelf/book/meta.json");
    fs::write(&path, serde_json::to_vec(&entry).unwrap()).unwrap();
    let key = host.bookshelf().list().unwrap().remove(0).book_key;
    assert!(!key.is_empty());
    let mut reader = McpServer::with_host(host.clone(), false);
    reader
        .dispatch_tool("open_from_bookshelf", &json!({"project_id":"book"}), None)
        .unwrap();
    reader
        .session
        .edit_block(NodeId(1), 0, "New revision".into())
        .unwrap();
    let saved = reader
        .dispatch_tool("save_to_bookshelf", &json!({}), None)
        .unwrap();
    assert_eq!(saved["book_key"], key);
    assert_eq!(host.bookshelf().list().unwrap()[0].book_key, key);
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn binary_inputs_follow_one_source_policy_in_every_tool() {
    let (tmp, host) = temp_mcp_host("input-parity");
    fs::create_dir_all(&tmp).unwrap();
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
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
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "inline-fleuron",
                "base64_data": svg_b64,
                "filename": "fleuron.svg"
            }),
            None,
        )
        .expect("stdio register_asset via base64_data");
    assert_eq!(asset["asset_id"], "inline-fleuron");
    assert_eq!(asset["filenames"], json!(["inline-fleuron.svg"]));
    assert_eq!(
        asset["saved_paths"].as_array().map(Vec::len),
        Some(1),
        "stdio reports the saved path"
    );
    let font = srv
        .dispatch_tool(
            "register_font",
            &json!({
                "base64_data": encode_base64(&bundled_font()),
                "filename": "Inline-Regular.ttf"
            }),
            None,
        )
        .expect("stdio register_font via base64_data");
    assert_eq!(font["filenames"], json!(["Inline-Regular.ttf"]));
    assert_eq!(font["saved_paths"].as_array().map(Vec::len), Some(1));
    // A stdio `path` still works and goes through the same resolver.
    srv.dispatch_tool(
        "register_local_asset",
        &json!({
            "category": "ornaments",
            "asset_id": "disk-fleuron",
            "path": disk_path
        }),
        None,
    )
    .expect("stdio register_asset via path");
    let listing = srv
        .dispatch_tool("list_local_assets", &json!({}), None)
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
        ("append_manuscript", two_sources(json!({}))),
        ("stage_replace_manuscript", two_sources(json!({}))),
        ("stage_asset_batch", two_sources(json!({}))),
        ("apply_preset", two_sources(json!({}))),
        ("load_project_archive", two_sources(json!({}))),
        (
            "replace_book_asset",
            two_sources(json!({ "asset_id": "img-1" })),
        ),
        ("register_font", two_sources(json!({}))),
        (
            "register_local_asset",
            two_sources(json!({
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

    // A tool whose source may be inline names every accepted source when none is given.
    let err = srv
        .dispatch_tool("apply_preset", &json!({}), None)
        .expect_err("apply_preset needs a source");
    assert!(err.contains("'preset_json'"), "{err:?}");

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
            ("load_project_archive", path_plus(json!({}))),
            (
                "replace_book_asset",
                path_plus(json!({ "asset_id": "img-1" })),
            ),
            ("register_font", path_plus(json!({}))),
            (
                "register_local_asset",
                path_plus(json!({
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
    let http = http_ctx(&files);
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
            "save_project_archive",
            json!({ "output_path": missing_path }),
            None,
            "no_project",
        ),
        ("save_to_bookshelf", json!({}), None, "no_project"),
        (
            "open_from_bookshelf",
            json!({ "project_id": "nowhere" }),
            None,
            "invalid_input",
        ),
        (
            "delete_from_bookshelf",
            json!({ "project_id": "../escape" }),
            None,
            "invalid_input",
        ),
        (
            "list_bookshelf",
            json!({ "label": "x" }),
            None,
            "invalid_input",
        ),
        (
            "remove_local_asset",
            json!({ "category": "ornaments", "asset_id": "../escape" }),
            None,
            "invalid_input",
        ),
        (
            "register_font",
            json!({ "base64_data": "QUFB" }),
            None,
            "invalid_input",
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
fn print_warnings_follow_the_exported_pages_and_repeat_once_per_bundle() {
    use quire_core::impose::{ImpositionSpec, generate_calibration_sheet_pdf, impose_folio_pdf};

    let (tmp, host) = temp_mcp_host("print-warnings");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let mut srv = McpServer::with_host(host, false);
    // Make 56 A5 pages from two reusable vector pages, with no font or typesetting dependency.
    let source = impose_folio_pdf(
        &generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap(),
        &ImpositionSpec {
            sheet_width_mm: 148.0,
            sheet_height_mm: 210.0,
            page_range: Some(["1-2"; 56].join(",")),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(source.output_pdf_pages, 56);
    srv.session
        .import_pdf(Some("press.pdf"), source.pdf_bytes)
        .unwrap();

    let check = |output: &Value, expected: &[&str]| {
        let warnings = output["structured_warnings"].as_array().unwrap();
        assert_eq!(warnings.len(), expected.len(), "{output}");
        assert_eq!(output["warnings"].as_array().unwrap().len(), expected.len());
        for (i, code) in expected.iter().enumerate() {
            assert_eq!(warnings[i]["code"], *code);
            assert_eq!(warnings[i]["detail"], json!({ "kind": code }));
            assert_eq!(warnings[i]["informational"], false);
            assert_eq!(output["warnings"][i], warnings[i]["message"]);
        }
    };
    // Until the printer is checked, every sheet file says so and the sample sheet does not.
    let codes = |output: &Value| -> Vec<String> {
        output["structured_warnings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w["code"].as_str().unwrap().to_owned())
            .collect()
    };
    for args in [
        json!({ "all_signatures_zip": true }),
        json!({ "signature_index": 1 }),
        json!({}),
    ] {
        let sheets = srv.dispatch_tool("impose_pdf", &args, Some(&http)).unwrap();
        assert!(
            codes(&sheets).contains(&"printer_not_checked".to_owned()),
            "{args}: {sheets}"
        );
    }
    let sample = srv
        .dispatch_tool(
            "export_test_print",
            &json!({ "page": 1, "imposed_sheet": true }),
            Some(&http),
        )
        .unwrap();
    assert!(
        !codes(&sample).contains(&"printer_not_checked".to_owned()),
        "{sample}"
    );
    // The calibration sheet is how the printer gets checked: it never asks for the check.
    let calibration = srv
        .dispatch_tool("generate_calibration_sheet", &json!({}), Some(&http))
        .unwrap();
    assert!(
        !calibration.to_string().contains("printer_not_checked"),
        "{calibration}"
    );
    for (width, trim, expected) in [
        (
            25,
            true,
            &["sewing_marks_suppressed", "trim_marks_suppressed"][..],
        ),
        (20, false, &[][..]),
        (20, true, &["trim_marks_suppressed"][..]),
    ] {
        srv.dispatch_tool(
            "set_imposition",
            &json!({ "patch": {
                "custom_signatures": [4, 3, 3, 4],
                "sewing_marks": {
                    "mode": "signature_center", "stations": 9, "margin_mm": 15,
                    "tape_width_mm": width
                },
                "trim_marks": trim,
                "printer_checked": true
            } }),
            Some(&http),
        )
        .unwrap();
        let bundle = srv
            .dispatch_tool(
                "impose_pdf",
                &json!({ "all_signatures_zip": true }),
                Some(&http),
            )
            .unwrap();
        assert_eq!(bundle["signature_count"], 4);
        check(&bundle, expected);
        for page in [1, 18, 56] {
            let sample = srv.dispatch_tool(
                "export_test_print",
                &json!({ "page": page, "imposed_sheet": true, "output_path": tmp.join("sheet.pdf") }),
                None,
            ).unwrap();
            check(&sample, expected);
        }
        let trim_page = srv
            .dispatch_tool("export_test_print", &json!({ "page": 18 }), Some(&http))
            .unwrap();
        check(&trim_page, &[]);
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn imposed_downloads_and_extracted_signatures_identify_the_same_print_pass() {
    let (tmp, host) = temp_mcp_host("pass-name");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Press"))
        .unwrap();
    for (mode, pass, reverse) in [
        ("duplex", "", true),
        ("manual_duplex", "-manual", false),
        ("fronts_only", "-fronts", false),
        ("backs_only", "-backs", true),
    ] {
        let download = |srv: &mut McpServer, mut args: Value| {
            let out = srv.dispatch_tool("impose_pdf", &args, Some(&http)).unwrap();
            let token = out["download_url"]
                .as_str()
                .unwrap()
                .rsplit('/')
                .next()
                .unwrap();
            let file = files.get_for_session(token, &http.session_id).unwrap();
            args["output_path"] = json!(tmp.join(&file.filename));
            let saved = srv.dispatch_tool("impose_pdf", &args, None).unwrap();
            for result in [&out, &saved] {
                assert_eq!(result["duplex_mode"], mode);
                assert_eq!(result["reverse_manual_backs"], reverse);
            }
            file
        };
        srv.dispatch_tool(
            "set_imposition",
            &json!({ "volume_id": 1, "patch": {
                "duplex_mode": mode, "reverse_manual_backs": reverse,
                "sheet_width_mm": 420, "sheet_height_mm": 297,
                "sheets_per_signature": 1, "front_flyleaves": 2
            } }),
            Some(&http),
        )
        .unwrap();
        let whole = download(&mut srv, json!({ "volume_id": 1 }));
        assert_eq!(whole.filename, format!("press-imposed{pass}-a3.pdf"));
        let single = download(&mut srv, json!({ "volume_id": 1, "signature_index": 2 }));
        assert_eq!(single.filename, format!("press-imposed-sig-2{pass}-a3.pdf"));
        let bundle = download(
            &mut srv,
            json!({ "volume_id": 1, "all_signatures_zip": true }),
        );
        assert_eq!(bundle.filename, format!("press-signatures{pass}.zip"));
        let mut archive = zip::ZipArchive::new(fs::File::open(bundle.path).unwrap()).unwrap();
        let count = archive.len();
        assert!(count >= 2);
        for sig in 1..=count {
            let entry = archive.by_index(sig - 1).unwrap();
            assert_eq!(
                entry.name().unwrap(),
                format!("press-vol1-sig-{sig:02}-of-{count:02}{pass}-a3.pdf")
            );
        }
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn compile_book_download_is_named_after_the_volume_trim_size() {
    let (tmp, host) = temp_mcp_host("trim-name");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Trim Name"))
        .unwrap();

    let compiled_name = |srv: &mut McpServer| {
        let out = srv
            .dispatch_tool("compile_book", &json!({ "volume_id": 1 }), Some(&http))
            .expect("compile_book over HTTP");
        let token = out["download_url"]
            .as_str()
            .and_then(|url| url.rsplit('/').next())
            .expect("download_url")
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
        "set_session_limits",
        json!({ "memory_profile": "low_memory" }),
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
fn imposition_previews_follow_the_current_compile_and_validate_ranges_before_planning() {
    let (tmp, host) = temp_mcp_host("preview-pages");
    let mut srv = McpServer::with_host(host, false);
    let manuscript = format!("# Opening\n\n{}", "A short line.\n\n".repeat(280));
    srv.dispatch_tool(
        "import_source",
        &json!({
            "filename": "opening.md", "base64_data": encode_base64(manuscript.as_bytes())
        }),
        None,
    )
    .unwrap();
    let output = tmp.join("signature.pdf");
    for size in [11, 16] {
        srv.dispatch_tool("set_typography", &json!({"patch": {
            "font_size_pt": size, "leading_pt": size + 8, "trim_width_mm": 105, "trim_height_mm": 155
        }}), None).unwrap();
        let before = srv
            .dispatch_tool("preview_imposition", &json!({}), None)
            .unwrap();
        assert_eq!(before["total_pages_estimated"], true);
        let diag = srv.dispatch_tool("compile_book", &json!({}), None).unwrap();
        let last = diag["total_pages"].as_u64().unwrap();
        for range in [None, Some(last.to_string()), Some(format!("{last},1,2-"))] {
            srv.dispatch_tool(
                "set_imposition",
                &json!({"patch": {"page_range": range}}),
                None,
            )
            .unwrap();
            let imposed = srv
                .dispatch_tool("impose_pdf", &json!({"output_path":output}), None)
                .unwrap();
            for view in ["front", "back", "light_table"] {
                let preview = srv
                    .dispatch_tool("preview_imposition", &json!({"view": view}), None)
                    .unwrap();
                assert_eq!(preview["total_pages_estimated"], false);
                assert_eq!(preview["plan"], imposed["plan"]);
            }
        }
        srv.dispatch_tool(
            "set_imposition",
            &json!({"patch": {"page_range": null}}),
            None,
        )
        .unwrap();
    }
    srv.dispatch_tool(
        "set_typography",
        &json!({"patch":{"font_size_pt":12}}),
        None,
    )
    .unwrap();
    srv.dispatch_tool(
        "set_imposition",
        &json!({"patch":{"page_range":"9999"}}),
        None,
    )
    .unwrap();
    let err = call(&mut srv, "preview_imposition", json!({}), None);
    assert_eq!(
        assert_structured_error(&err, "unresolved page range")["code"],
        "invalid_input"
    );
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn print_files_refuse_visible_oversize_art_while_proofs_report_it_and_allow_recovery() {
    use base64::Engine;
    use quire_core::model::AssetId;

    // A 1 px GIF frame on a 9000 px square canvas.
    let mut assets = AssetStore::default();
    assets.insert(
        "scan.gif",
        "image/gif",
        base64::engine::general_purpose::STANDARD
            .decode("R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
            .unwrap(),
    );
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Art".into(),
            blocks: vec![Block::Image {
                asset_id: AssetId("scan.gif".into()),
                alt: "Sample".into(),
                caption: None,
            }],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    let (tmp, host) = temp_mcp_host("print-proof");
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let target = tmp.join("print.pdf");
    for ctx in [None, Some(&http)] {
        srv.session.load_project_archive(&archive).unwrap();
        let output = |mut args: Value| {
            if ctx.is_none() {
                args["output_path"] = json!(target);
            }
            args
        };
        let exports = [
            ("impose_pdf", json!({})),
            ("impose_pdf", json!({"signature_index": 1})),
            ("impose_pdf", json!({"all_signatures_zip": true})),
            ("compile_book", json!({})),
        ];
        for (name, args) in &exports {
            let result = call(&mut srv, name, output(args.clone()), ctx);
            let error = assert_structured_error(&result, name);
            assert_eq!(error["reason"], "image_pixel_limit");
            assert_eq!(error["limit"], quire_core::images::MAX_IMAGE_PIXELS);
            assert!(error["message"].as_str().unwrap().contains("scan.gif"));
            assert!(!target.exists());
        }
        let diag = srv
            .dispatch_tool("compile_book", &output(json!({"proof":true})), ctx)
            .unwrap();
        let page = &diag["image_warnings"][0]["page"];
        assert!(page.is_number());
        for (name, args) in [
            ("compile_book", json!({"proof": true})),
            ("impose_pdf", json!({"proof": true})),
            ("export_test_print", json!({"page":page})),
            (
                "export_test_print",
                json!({"page":page,"imposed_sheet":true}),
            ),
            ("export_test_print", json!({"node_id":1})),
            (
                "export_test_print",
                json!({"node_id":1,"imposed_sheet":true}),
            ),
        ] {
            let result = srv.dispatch_tool(name, &output(args), ctx).unwrap();
            assert!(
                result["structured_warnings"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|w| w["detail"]["kind"] == "unreadable_image"),
                "{name} {result}"
            );
            assert!(if ctx.is_some() {
                result["download_url"].is_string()
            } else {
                target.exists()
            });
        }
        for args in [
            json!({"proof":true,"all_signatures_zip":true}),
            json!({"proof":true,"signature_index":1}),
        ] {
            let result = call(&mut srv, "impose_pdf", output(args), ctx);
            assert_eq!(
                assert_structured_error(&result, "signature proof")["code"],
                "invalid_input"
            );
        }
        srv.dispatch_tool(
            "configure_image",
            &json!({"asset_id":"scan.gif","spec":{"placement":"hidden"}}),
            ctx,
        )
        .unwrap();
        for (name, args) in exports {
            srv.dispatch_tool(name, &output(args), ctx).unwrap();
        }
        srv.dispatch_tool("undo", &json!({}), ctx).unwrap();
        let result = call(&mut srv, "impose_pdf", output(json!({})), ctx);
        assert_eq!(
            assert_structured_error(&result, "undo hide")["reason"],
            "image_pixel_limit"
        );
        if ctx.is_none() {
            fs::remove_file(&target).unwrap();
        }
    }
    files.cleanup();
    let _ = fs::remove_dir_all(tmp);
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
        "save_to_bookshelf",
        json!({ "project_id": "io-book" }),
        None,
    );
    let shelf_structured = assert_structured_error(&shelf_err, "bookshelf I/O failure");
    assert_eq!(shelf_structured["code"], "io_error", "{shelf_structured}");

    let asset_err = call(
        &mut srv,
        "register_local_asset",
        json!({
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
        "save_project_archive",
        json!({ "output_path": dir_target.to_str().unwrap() }),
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
        "register_local_asset",
        json!({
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
        "register_local_asset",
        json!({
            "category": "initials",
            "asset_id": "init-a",
            "base64_data": encode_base64(ORNAMENT_SVG),
            "filename": "A.svg",
            "overwrite": true
        }),
        None,
    );
    assert_eq!(ok_overwrite["isError"], false, "{ok_overwrite}");

    // Registering a font that already exists in local_assets fails with structured `asset_exists`.
    let sample_font = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .expect("read LiberationSerif-Regular.ttf");
    let font_b64 = encode_base64(&sample_font);
    let font_first = call(
        &mut srv,
        "register_font",
        json!({
            "filename": "ContractFont.ttf",
            "base64_data": font_b64,
            "overwrite": false
        }),
        None,
    );
    assert_eq!(font_first["isError"], false, "{font_first}");
    let font_dup = call(
        &mut srv,
        "register_font",
        json!({
            "filename": "ContractFont.ttf",
            "base64_data": font_b64,
            "overwrite": false
        }),
        None,
    );
    let font_dup_structured = assert_structured_error(&font_dup, "duplicate font conflict");
    assert_eq!(
        font_dup_structured["code"], "asset_exists",
        "{font_dup_structured}"
    );

    // Out-of-range `signature_index` (both 0 and > num_sigs) carries `invalid_input` in MCP `_meta.quire_error`.
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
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
    assert!(
        inspect_body["state_version"].is_u64(),
        "inspect_structure must expose state_version"
    );
    assert!(
        inspect_body["bounds"]["nudge"]["max_leading_delta_pt"]["max"].is_f64(),
        "inspect_structure must expose ContractBounds"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn node_kind_choices_match_core_grouping_and_leaf_updates_on_both_transports() {
    use crate::mcp::McpTransport;
    use crate::mcp::schema::{schema_for_validation, tool_definitions};
    use quire_core::structure::group_literary_nodes;

    let (tmp, host) = temp_mcp_host("node-kinds");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let archive = sample_archive("Node kinds");
    let schema = schema_for_validation::<NodeKind>();
    let kinds = schema["enum"].as_array().unwrap();
    for ctx in [None, Some(&http)] {
        let mut srv = McpServer::with_host(Arc::clone(&host), false);
        let tools = tool_definitions(McpTransport::from_http_ctx(ctx))
            .as_array()
            .unwrap();
        let choices = |name: &str| {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            tool["inputSchema"]["properties"]["kind"]["enum"]
                .as_array()
                .unwrap()
        };
        let group = choices("group_nodes");
        let update = choices("update_node");
        assert!(group.iter().all(|value| kinds.contains(value)));
        assert!(update.contains(&Value::Null));
        for value in kinds {
            srv.session.load_project_archive(&archive).unwrap();
            let kind = serde_json::from_value(value.clone()).unwrap();
            let mut work = srv.session.project().unwrap().work().unwrap().clone();
            let allowed =
                group_literary_nodes(&mut work, kind, "Section".into(), &[NodeId(1)]).is_ok();
            assert_eq!(group.contains(value), allowed, "group_nodes.kind={value}");
            let version = srv.session.state_version();
            let result = srv.dispatch_tool(
                "group_nodes",
                &json!({"kind": value, "title": "Section", "member_ids": [1]}),
                ctx,
            );
            if allowed {
                let id = result.unwrap()["created_node_id"].clone();
                srv.dispatch_tool("ungroup_node", &json!({"node_id": id}), ctx)
                    .unwrap();
            } else {
                assert_eq!(result.unwrap_err().structured.code, "invalid_input");
                assert_eq!(srv.session.state_version(), version);
            }

            assert!(update.contains(value), "update_node.kind={value}");
            srv.dispatch_tool("update_node", &json!({"node_id": 1, "kind": value}), ctx)
                .unwrap();
            assert_eq!(
                srv.session.project().unwrap().work().unwrap().tree[0].kind,
                kind
            );
        }
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_block_writes_validate_the_version_returned_by_read_chapter_on_both_transports() {
    use crate::mcp::McpTransport;
    use crate::mcp::schema::tool_definitions;

    let (tmp, host) = temp_mcp_host("chapter-version");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let archive = sample_archive("Versioned block edits");
    for ctx in [None, Some(&http)] {
        let mut srv = McpServer::with_host(Arc::clone(&host), false);
        srv.session.load_project_archive(&archive).unwrap();
        let tools = tool_definitions(McpTransport::from_http_ctx(ctx))
            .as_array()
            .unwrap();
        let read = |srv: &mut McpServer| {
            srv.dispatch_tool("read_chapter", &json!({"node_id": 1}), ctx)
                .unwrap()
        };
        let original = read(&mut srv);
        let version = original["state_version"].as_u64().unwrap();
        assert_eq!(version, srv.session.state_version());
        let edited = call(
            &mut srv,
            "edit_block",
            json!({
                "node_id": 1, "block_index": 0, "new_text": "Current text", "expected_state_version": version
            }),
            ctx,
        );
        assert_eq!(edited["isError"], false, "{edited}");
        let current = read(&mut srv);
        assert_eq!(current["blocks"][0]["text"], "Current text");
        assert_ne!(current["state_version"], version);
        for (name, mut args) in [
            (
                "edit_block",
                json!({"node_id": 1, "block_index": 0, "align": "right"}),
            ),
            ("delete_blocks", json!({"node_id": 1, "block_indices": [0]})),
        ] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            let schema = &tool["inputSchema"];
            assert!(schema["properties"]["expected_state_version"].is_object());
            assert!(
                !schema["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("expected_state_version"))
            );
            for (value, code) in [
                (json!(-1), "invalid_input"),
                (json!("1"), "invalid_input"),
                (json!(version), "stale_preview"),
            ] {
                args["expected_state_version"] = value;
                let result = call(&mut srv, name, args.clone(), ctx);
                assert_eq!(assert_structured_error(&result, name)["code"], code);
                assert_eq!(read(&mut srv), current);
            }
        }
        let deleted = call(
            &mut srv,
            "delete_blocks",
            json!({
                "node_id": 1, "block_indices": [0], "expected_state_version": current["state_version"]
            }),
            ctx,
        );
        assert_eq!(deleted["isError"], false, "{deleted}");
        assert_eq!(read(&mut srv)["total_blocks"], 0);
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn replace_text_takes_a_pattern_and_names_its_fault_on_both_transports() {
    let (tmp, host) = temp_mcp_host("replace-pattern");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let pdf = quire_core::impose::generate_calibration_sheet_pdf(&Default::default()).unwrap();
    for ctx in [None, Some(&http)] {
        let mut srv = McpServer::with_host(Arc::clone(&host), false);
        let source = encode_base64(b"# Glue\n\nSee p. 12-14 and p. 7.\n");
        let import = json!({ "filename": "book.md", "base64_data": source });
        srv.dispatch_tool("import_source", &import, None).unwrap();
        let text = |srv: &mut McpServer| {
            srv.dispatch_tool("read_chapter", &json!({ "node_id": 1 }), ctx)
                .unwrap()["blocks"][0]["text"]
                .clone()
        };
        let swap = json!({ "find": r"P\. (\d+)(-(\d+))?", "replace": "$$$1$2", "regex": true });
        let args = |extra: Value| {
            let mut args = swap.clone();
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            args
        };

        // Patterns follow the same case option as literal text, on by default.
        let cased = call(&mut srv, "replace_text", args(json!({})), ctx);
        assert_eq!(tool_json(&cased)["replacements"], 0);
        let review = args(json!({ "case_sensitive": false, "dry_run": true }));
        let dry = tool_json(&call(&mut srv, "replace_text", review, ctx));
        assert_eq!(dry["replacements"], 2);
        assert_eq!(dry["samples"][0]["after"], "See $12-14 and $7.");
        assert_eq!(text(&mut srv), "See p. 12-14 and p. 7.");

        // Without a replacement the same call only searches.
        let mut search = json!({ "find": r"\d+", "regex": true, "dry_run": true });
        let found = tool_json(&call(&mut srv, "replace_text", search.clone(), ctx));
        assert_eq!(
            (&found["matches"], &found["replacements"]),
            (&json!(3), &json!(0))
        );
        assert_eq!(found["by_node"][0]["count"], 3);
        let hit = &found["samples"][0]["segments"][1];
        assert_eq!((&hit["text"], &hit["ordinal"]), (&json!("12"), &json!(0)));
        assert!(hit.get("after").is_none(), "{hit}");
        search["dry_run"] = json!(false);
        let refused = call(&mut srv, "replace_text", search, ctx);
        let error = assert_structured_error(&refused, "a search writes nothing");
        assert_eq!(error["code"], "invalid_input", "{error}");
        // Text put back as it was is no edit.
        let same = json!({ "find": "(.+)", "replace": "$1", "regex": true });
        let same = tool_json(&call(&mut srv, "replace_text", same, ctx));
        assert_eq!(
            (&same["matches"], &same["replacements"]),
            (&json!(1), &json!(0))
        );
        assert_eq!(same["state_version"], dry["state_version"]);
        let both = args(json!({ "dry_run": true, "skip": [], "only": [] }));
        let refused = call(&mut srv, "replace_text", both, ctx);
        let error = assert_structured_error(&refused, "one way to choose matches");
        assert_eq!(error["code"], "invalid_input", "{error}");

        let apply = args(json!({
            "case_sensitive": false, "expected_state_version": dry["state_version"],
            "only": [{ "node_id": 1, "block_index": 0, "ordinal": 1 }],
        }));
        call(&mut srv, "replace_text", apply, ctx);
        assert_eq!(text(&mut srv), "See p. 12-14 and $7.");

        for (find, reason, limit) in [
            ("p. (", "invalid_pattern", Value::Null),
            (
                r"(?:\w{100}){100}",
                "pattern_too_complex",
                json!(quire_core::policy::MAX_REGEX_COMPILED_BYTES),
            ),
        ] {
            let args = json!({ "find": find, "replace": "", "regex": true, "dry_run": true });
            let result = call(&mut srv, "replace_text", args.clone(), ctx);
            let error = assert_structured_error(&result, find);
            assert_eq!(error["code"], "invalid_input", "{error}");
            assert_eq!(error["reason"], reason, "{error}");
            assert_eq!(error["limit"], limit, "{error}");
            // The same text is a plain search without the option.
            let mut literal = args;
            literal["regex"] = json!(false);
            assert_eq!(
                call(&mut srv, "replace_text", literal, ctx)["isError"],
                false
            );
        }

        srv.session
            .import_pdf(Some("scan.pdf"), pdf.clone())
            .unwrap();
        let refused = call(&mut srv, "replace_text", swap, ctx);
        let error = assert_structured_error(&refused, "a PDF has no text to search");
        assert_eq!(error["code"], "unsupported_for_pdf");
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn history_checks_the_inspected_version_before_popping_either_stack_on_both_transports() {
    use crate::mcp::McpTransport;
    use crate::mcp::schema::tool_definitions;

    let (tmp, host) = temp_mcp_host("history-version");
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let archive = sample_archive("Versioned history");
    for ctx in [None, Some(&http)] {
        let mut srv = McpServer::with_host(Arc::clone(&host), false);
        srv.session.load_project_archive(&archive).unwrap();
        let tools = tool_definitions(McpTransport::from_http_ctx(ctx))
            .as_array()
            .unwrap();
        let inspect = |srv: &mut McpServer| {
            srv.dispatch_tool("inspect_structure", &json!({"tree_limit": 0}), ctx)
                .unwrap()
        };
        let mut stale = inspect(&mut srv)["state_version"].clone();
        srv.dispatch_tool(
            "edit_block",
            &json!({
                "node_id": 1, "block_index": 0, "new_text": "Revised"
            }),
            ctx,
        )
        .unwrap();
        for name in ["undo", "redo"] {
            let tool = tools.iter().find(|tool| tool["name"] == name).unwrap();
            let schema = &tool["inputSchema"];
            assert!(schema["properties"]["expected_state_version"].is_object());
            assert!(schema["required"].as_array().is_none_or(Vec::is_empty));
            let before = inspect(&mut srv);
            for (value, code) in [
                (json!("1"), "invalid_input"),
                (json!(-1), "invalid_input"),
                (stale, "stale_preview"),
            ] {
                let result = call(
                    &mut srv,
                    name,
                    json!({"expected_state_version": value}),
                    ctx,
                );
                assert_eq!(assert_structured_error(&result, name)["code"], code);
                assert_eq!(inspect(&mut srv), before);
            }
            stale = before["state_version"].clone();
            let result = srv
                .dispatch_tool(name, &json!({"expected_state_version": stale}), ctx)
                .unwrap();
            assert_eq!(result["scope"], before[format!("{name}_scope")]);
        }
    }
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_contracts_stale_preview_splits_nudge_and_special_pages() {
    let (tmp, host) = temp_mcp_host("wave1a-contracts");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Wave 1A Contract Book"))
        .unwrap();

    // 1. Inspect structure returns state_version and ContractBounds.
    let inspect = call(&mut srv, "inspect_structure", json!({}), None);
    assert_eq!(inspect["isError"], false, "{inspect}");
    let inspect_body: Value =
        serde_json::from_str(inspect["content"][0]["text"].as_str().unwrap()).unwrap();
    let v0 = inspect_body["state_version"].as_u64().unwrap();
    assert_eq!(
        inspect_body["bounds"]["nudge"]["max_leading_delta_pt"]["max"],
        json!(1.2)
    );

    // 2. Dry-run split preview does not mutate state_version and returns leaf estimates.
    let split_preview = call(
        &mut srv,
        "auto_split_books",
        json!({
            "target_pages": 300,
            "dry_run": true
        }),
        None,
    );
    assert_eq!(split_preview["isError"], false, "{split_preview}");
    let split_body: Value =
        serde_json::from_str(split_preview["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(split_body["state_version"], json!(v0));
    assert!(split_body["leaves"].is_array());

    // 3. Stale expected_state_version fails with `_meta.quire_error.code == "stale_preview"`.
    let stale_replace = call(
        &mut srv,
        "replace_text",
        json!({
            "find": "paragraph",
            "replace": "passage",
            "dry_run": false,
            "expected_state_version": v0 + 99
        }),
        None,
    );
    let stale_err = assert_structured_error(&stale_replace, "stale replace");
    assert_eq!(stale_err["code"], "stale_preview", "{stale_err}");

    let stale_smarten = call(
        &mut srv,
        "smart_typography",
        json!({
            "dry_run": false,
            "expected_state_version": v0 + 99
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&stale_smarten, "stale smarten")["code"],
        "stale_preview"
    );

    let stale_split = call(
        &mut srv,
        "auto_split_books",
        json!({
            "target_pages": 300,
            "dry_run": false,
            "expected_state_version": v0 + 99
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&stale_split, "stale split")["code"],
        "stale_preview"
    );

    let stale_nudge = call(
        &mut srv,
        "nudge_trailing_pages",
        json!({
            "volume_id": 1,
            "dry_run": false,
            "expected_state_version": v0 + 99
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&stale_nudge, "stale nudge")["code"],
        "stale_preview"
    );

    // 4. nudge_trailing_pages refuses out-of-range leading delta instead of clamping.
    let bad_nudge = call(
        &mut srv,
        "nudge_trailing_pages",
        json!({
            "volume_id": 1,
            "max_leading_delta_pt": 1.5,
            "dry_run": true
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&bad_nudge, "out-of-range nudge")["code"],
        "invalid_input"
    );

    // 5. Named page selector on preview_chapter renders title_page and end_page SVGs.
    for kind in ["title_page", "end_page"] {
        let preview = call(
            &mut srv,
            "preview_chapter",
            json!({ "volume_id": 1, "page_kind": kind }),
            None,
        );
        assert_eq!(preview["isError"], false, "{kind}: {preview}");
        let body: Value =
            serde_json::from_str(preview["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            body["svgs"][0].as_str().is_some_and(|s| s.contains("<svg")),
            "{kind} preview must return SVG: {body}"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn image_batch_uploads_require_complete_ranges_and_the_owning_session() {
    use quire_core::images::MAX_IMAGE_ASSET_BYTES;
    use std::io::Write;

    let (tmp, host) = temp_mcp_host("image-bundle");
    let mut server = McpServer::with_host(host, false);
    server
        .session
        .load_project_archive(&sample_archive("Batch"))
        .unwrap();
    let store = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&store);
    let mut other = http_ctx(&store);
    other.session_id = "other".into();
    let (token, _) = store
        .put_from_writer(
            &http.session_id,
            "pick.bin",
            "application/octet-stream",
            3,
            |file| file.write_all(b"abc").map(|_| 3),
        )
        .unwrap();
    let (output, _) = store
        .put(&http.session_id, "out", "application/octet-stream", b"abc")
        .unwrap();
    let ranges = json!([
        {"filename":"a.png","byte_offset":0,"byte_len":1},
        {"filename":"huge.png","byte_offset":1,"byte_len":0,"declared_size_bytes":MAX_IMAGE_ASSET_BYTES+1},
        {"filename":"b.png","byte_offset":1,"byte_len":2}
    ]);
    let bundled = json!({"files":ranges, "bundle_upload_id":token});
    let mut reject = |args: Value, ctx: Option<&HttpContext>| {
        let reply = call(&mut server, "stage_asset_batch", args.clone(), ctx);
        assert_eq!(
            assert_structured_error(&reply, "invalid batch")["code"],
            "invalid_input",
            "{args}"
        );
    };
    reject(bundled.clone(), None);
    reject(bundled.clone(), Some(&other));
    reject(json!({"files":ranges}), Some(&http));
    reject(json!({"bundle_upload_id":token}), Some(&http));
    reject(
        json!({"files":ranges, "bundle_upload_id":output}),
        Some(&http),
    );
    for key in ["path", "base64_data", "upload_id", "filename"] {
        let mut args = bundled.clone();
        args[key] = json!("unexpected");
        reject(args, Some(&http));
    }
    for key in ["path", "base64_data", "upload_id"] {
        let mut args = bundled.clone();
        args["files"][0][key] = json!("unexpected");
        reject(args, Some(&http));
    }
    for (key, values) in [
        ("byte_offset", vec![json!(0), json!(2), Value::Null]),
        ("byte_len", vec![json!(1), json!(3), json!(-1), Value::Null]),
        ("declared_size_bytes", vec![json!(0), json!(3)]),
    ] {
        for value in values {
            let mut args = bundled.clone();
            args["files"][2][key] = value;
            reject(args, Some(&http));
        }
    }
    let empty = json!({"files":[{"filename":"empty.png", "byte_offset":0,"byte_len":0}]});
    reject(empty.clone(), None);
    let staged = server
        .dispatch_tool("stage_asset_batch", &empty, Some(&http))
        .unwrap();
    assert_eq!(staged["total_files"], 1);
    assert_eq!(staged["rows"][0]["size_bytes"], 0);
    let staged = server
        .dispatch_tool("stage_asset_batch", &bundled, Some(&http))
        .unwrap();
    for (row, size) in [1, MAX_IMAGE_ASSET_BYTES + 1, 2].into_iter().enumerate() {
        assert_eq!(staged["rows"][row]["filename"], ranges[row]["filename"]);
        assert_eq!(staged["rows"][row]["size_bytes"], size);
    }
    let stale = call(
        &mut server,
        "apply_asset_batch",
        json!({
            "batch_id": staged["batch_id"], "expected_state_version": staged["state_version"].as_u64().unwrap()+1,
        }),
        Some(&http),
    );
    assert_eq!(
        assert_structured_error(&stale, "stale batch")["code"],
        "stale_preview"
    );
    store.revoke_session(&http.session_id);
    let revoked = call(&mut server, "stage_asset_batch", bundled, Some(&http));
    assert_eq!(
        assert_structured_error(&revoked, "revoked upload")["code"],
        "invalid_input"
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_batch_replace_added_pages_edit_proofing_and_asset_sniff_contracts() {
    use quire_core::model::AssetId;

    let (tmp, host) = temp_mcp_host("wave2a");
    fs::create_dir_all(&tmp).unwrap();
    let files = Arc::new(FileStore::new().unwrap());
    let http = http_ctx(&files);
    let mut srv = McpServer::with_host(host, false);
    srv.session.add_font_bytes(bundled_font());

    // Build an archive with one embedded SVG illustration and one paragraph.
    let mut assets = AssetStore::default();
    assets.insert("hero.svg", "image/svg+xml", ORNAMENT_SVG.to_vec());
    let work = Work {
        metadata: WorkMetadata {
            title: "Wave 2A MCP".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("alpha and alpha -- \"quote\"".into())]),
                Block::Image {
                    asset_id: AssetId("hero.svg".into()),
                    alt: "Hero".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    srv.session.load_project_archive(&archive).unwrap();

    // 1. Batch replace over MCP (stage loose file -> apply with expected_state_version -> discard).
    let imgs = srv
        .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
        .unwrap();
    let export_name = imgs[0]["export_name"].as_str().unwrap().to_string();
    let new_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="6"/></svg>"#;
    let staged = srv
        .dispatch_tool(
            "stage_asset_batch",
            &json!({
                "volume_id": 1,
                "files": [{
                    "filename": export_name,
                    "base64_data": encode_base64(new_svg),
                }]
            }),
            None,
        )
        .expect("stage loose batch via MCP");
    assert_eq!(staged["matched_count"], 1);
    let batch_id = staged["batch_id"].as_str().unwrap().to_string();
    let staged_ver = staged["state_version"].as_u64().unwrap();

    // HTTP mode must reject local `path` inside `files[]` entries.
    let path_err = call(
        &mut srv,
        "stage_asset_batch",
        json!({
            "files": [{ "filename": "hero.svg", "path": "/etc/passwd" }]
        }),
        Some(&http),
    );
    assert_eq!(
        assert_structured_error(&path_err, "http batch path blocked")["code"],
        "invalid_input"
    );

    for transport in [None, Some(&http)] {
        let preview = srv
            .dispatch_tool(
                "apply_asset_batch",
                &json!({
                    "batch_id": batch_id, "dry_run": true,
                    "selected_asset_ids": ["hero.svg"], "expected_state_version": staged_ver,
                }),
                transport,
            )
            .unwrap();
        for field in [
            "batch_id",
            "state_version",
            "projected_delta_bytes",
            "over_limit_bytes",
        ] {
            assert_eq!(preview[field], staged[field]);
        }
        assert!(preview.get("replaced_count").is_none());
    }

    let applied = srv
        .dispatch_tool(
            "apply_asset_batch",
            &json!({
                "batch_id": batch_id,
                "expected_state_version": staged_ver,
            }),
            None,
        )
        .expect("apply batch via MCP");
    assert_eq!(applied["replaced_count"], 1);
    let discarded = srv
        .dispatch_tool("discard_staged", &json!({ "kind": "asset_batch" }), None)
        .expect("discard empty batch");
    assert_eq!(discarded["discarded"], false);

    // 2. Book Pages: set_typography dry_run + added_pages + preview_chapter added_page SVG.
    let cur_ver = srv
        .dispatch_tool("get_volume_settings", &json!({ "volume_id": 1 }), None)
        .unwrap()["state_version"]
        .as_u64()
        .unwrap();
    let patch = json!({
        "added_pages": [{
            "id": "ded-mcp",
            "kind": "dedication",
            "position": { "slot": "after_title" },
            "starts_on": "recto",
            "text": "To every reader."
        }]
    });
    let dry = srv
        .dispatch_tool(
            "set_typography",
            &json!({
                "volume_id": 1,
                "patch": patch,
                "dry_run": true,
                "expected_state_version": cur_ver,
            }),
            None,
        )
        .expect("set_typography dry_run");
    assert!(dry["delta_pages"].as_i64().unwrap() >= 1);
    srv.dispatch_tool(
        "set_typography",
        &json!({
            "volume_id": 1,
            "patch": patch,
            "expected_state_version": cur_ver,
        }),
        None,
    )
    .expect("apply added_pages");
    let prev = srv
        .dispatch_tool(
            "preview_chapter",
            &json!({
                "volume_id": 1,
                "page_kind": "added_page",
                "added_page_id": "ded-mcp",
            }),
            None,
        )
        .expect("preview added_page");
    assert!(prev["svgs"][0].as_str().is_some_and(|s| s.contains("<svg")));

    // 3. Edit Proofing: plain_newline_unsupported error code + `only` single-occurrence replace.
    let nl_res = call(
        &mut srv,
        "edit_block",
        json!({
            "node_id": 1,
            "block_index": 0,
            "new_text": "line1\nline2",
            "format": "plain",
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&nl_res, "plain newline error")["code"],
        "plain_newline_unsupported"
    );
    let rep = srv
        .dispatch_tool(
            "replace_text",
            &json!({
                "find": "alpha",
                "replace": "BETA",
                "case_sensitive": true,
                "dry_run": false,
                "only": [{ "node_id": 1, "block_index": 0, "ordinal": 1 }],
            }),
            None,
        )
        .expect("single occurrence replace via MCP");
    assert_eq!(rep["replacements"], 1);
    let ch = srv
        .dispatch_tool("read_chapter", &json!({ "node_id": 1 }), None)
        .unwrap();
    assert_eq!(ch["blocks"][0]["text"], "alpha and BETA -- \"quote\"");

    // 4. local_assets register_asset sniffs real SVG over spoofed .png filename & rejects corrupt bytes without writing to disk.
    let bad_asset = call(
        &mut srv,
        "register_local_asset",
        json!({
            "category": "pages",
            "asset_id": "corrupt-plate",
            "base64_data": encode_base64(b"not an image"),
            "filename": "corrupt.png"
        }),
        None,
    );
    assert_eq!(
        assert_structured_error(&bad_asset, "corrupt page artwork")["code"],
        "invalid_input"
    );
    assert!(!tmp.join("assets/pages/corrupt-plate.png").exists());

    let spoofed = srv
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "pages",
                "asset_id": "sniffed-plate",
                "base64_data": encode_base64(ORNAMENT_SVG),
                "filename": "actually-svg.png"
            }),
            None,
        )
        .expect("sniffed SVG stored with .svg extension");
    assert_eq!(spoofed["asset_id"], "sniffed-plate");
    assert_eq!(spoofed["filenames"], json!(["sniffed-plate.svg"]));
    assert!(
        spoofed["saved_paths"][0]
            .as_str()
            .is_some_and(|p| p.ends_with("sniffed-plate.svg"))
    );
    assert!(tmp.join("assets/pages/sniffed-plate.svg").exists());

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

/// `set_typography` carries every craft setting through MCP: the accent color is stored in its
/// canonical uppercase form and anything that is not `#RRGGBB` is refused, a partial
/// `accent_targets` patch keeps the targets it does not name, and the book still compiles with
/// every option on. MCP advertises only `monospace_font`; the closed schema refuses the legacy
/// `code_font_family` name that stored projects and presets still read.
#[test]
fn set_typography_carries_craft_settings_through_mcp() {
    let (tmp, host) = temp_mcp_host("set-typography-craft");
    let mut srv = McpServer::with_host(host, false);
    srv.session
        .load_project_archive(&sample_archive("Craft Book"))
        .unwrap();
    let layout = |srv: &mut McpServer| {
        srv.dispatch_tool("get_volume_settings", &json!({ "volume_id": 1 }), None)
            .unwrap()["layout"]
            .clone()
    };

    srv.dispatch_tool(
        "set_typography",
        &json!({
            "volume_id": 1,
            "patch": {
                "accent_color": "#8b1a1a",
                "accent_targets": { "running_head": true, "rules": false },
                "chapter_title_size_pt": 22.0,
                "chapter_title_case": "small_caps",
                "chapter_title_tracking_em": 0.1,
                "chapter_label_mode": "labeled_roman",
                "chapter_label_text": "  Livro  ",
                "opening_lead_in": "words",
                "opening_lead_in_words": 3,
                "opening_lead_in_style": "bold_uppercase",
                "chapter_ornament_gap_mm": 4.0,
                "chapter_after_space_mm": 12.0,
                "running_head_size_pt": 9.0,
                "running_head_case": "uppercase",
                "running_head_italic": false,
                "running_head_tracking_em": 0.08,
                "running_head_recto": "book",
                "monospace_font": "Liberation Serif",
            }
        }),
        None,
    )
    .expect("craft patch applies");
    let l = layout(&mut srv);
    assert_eq!(l["accent_color"], "#8B1A1A");
    assert_eq!(
        l["accent_targets"],
        json!({ "headings": true, "drop_cap": true, "rules": false, "running_head": true })
    );
    assert_eq!(l["chapter_label_text"], "Livro");
    assert_eq!(l["monospace_font"], "Liberation Serif");
    for (field, want) in [
        ("chapter_title_size_pt", json!(22.0)),
        ("chapter_title_case", json!("small_caps")),
        ("chapter_label_mode", json!("labeled_roman")),
        ("opening_lead_in", json!("words")),
        ("opening_lead_in_words", json!(3)),
        ("opening_lead_in_style", json!("bold_uppercase")),
        ("chapter_ornament_gap_mm", json!(4.0)),
        ("chapter_after_space_mm", json!(12.0)),
        ("running_head_size_pt", json!(9.0)),
        ("running_head_case", json!("uppercase")),
        ("running_head_italic", json!(false)),
        ("running_head_recto", json!("book")),
    ] {
        assert_eq!(l[field], want, "{field}");
    }

    let pdf = tmp.join("craft.pdf");
    srv.dispatch_tool(
        "compile_book",
        &json!({ "volume_id": 1, "output_path": pdf.to_string_lossy() }),
        None,
    )
    .expect("craft book compiles");
    assert!(fs::metadata(&pdf).is_ok_and(|m| m.len() > 0));

    for bad in ["red", "#8B1A1", "#8B1A1AFF", "rgb(1,2,3)"] {
        let res = call(
            &mut srv,
            "set_typography",
            json!({ "volume_id": 1, "patch": { "accent_color": bad } }),
            None,
        );
        assert_eq!(
            assert_structured_error(&res, bad)["code"],
            "invalid_input",
            "{bad}"
        );
    }
    srv.dispatch_tool(
        "set_typography",
        &json!({ "volume_id": 1, "patch": { "accent_color": null, "monospace_font": null } }),
        None,
    )
    .expect("null clears");
    let l = layout(&mut srv);
    assert!(l.get("accent_color").is_none_or(Value::is_null), "{l}");
    let legacy = call(
        &mut srv,
        "set_typography",
        json!({ "volume_id": 1, "patch": { "code_font_family": "Liberation Serif" } }),
        None,
    );
    assert_eq!(
        assert_structured_error(&legacy, "legacy name")["code"],
        "invalid_input"
    );
    assert!(l.get("monospace_font").is_none_or(Value::is_null), "{l}");

    let _ = fs::remove_dir_all(&tmp);
}
