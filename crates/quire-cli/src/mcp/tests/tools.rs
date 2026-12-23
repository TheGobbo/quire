use std::fs;
use std::sync::Arc;

use serde_json::{Map, Value, json};

use crate::files::FileStore;
use crate::mcp::{HttpContext, McpServer};

use super::temp_mcp_host;

#[test]
fn mcp_update_node_sets_exclusion_idempotently_and_export_test_print() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    let work = Work {
        metadata: WorkMetadata {
            title: "Unified Bus Test".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening paragraph for test print.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Second chapter body.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();

    let (tmp, host) = temp_mcp_host("unified-bus");
    let mut srv = McpServer::with_host(host, false);
    srv.session.load_project_archive(&archive).unwrap();

    let empty_redo = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":100,"method":"tools/call","params":{"name":"redo","arguments":{}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(empty_redo["result"]["isError"], true);
    assert_eq!(
        empty_redo["result"]["_meta"]["quire_error"]["code"],
        "nothing_to_redo"
    );

    let excluded = srv
        .dispatch_tool(
            "update_node",
            &json!({ "node_id": 2, "excluded": true }),
            None,
        )
        .expect("exclude node");
    assert_eq!(excluded, json!({ "node_id": 2, "excluded": true }));
    let undo_depth = srv.session.undo_depth();
    srv.dispatch_tool(
        "update_node",
        &json!({ "node_id": 2, "excluded": true }),
        None,
    )
    .expect("excluding again is a no-op");
    assert_eq!(srv.session.undo_depth(), undo_depth);

    let restored = srv
        .dispatch_tool(
            "update_node",
            &json!({ "node_id": 2, "excluded": false }),
            None,
        )
        .expect("restore excluded node");
    assert_eq!(restored["excluded"], false);
    let renamed = srv
        .dispatch_tool("update_node", &json!({ "node_id": 2, "title": "B" }), None)
        .expect("rename node");
    assert_eq!(
        renamed,
        json!({ "node_id": 2 }),
        "excluded is absent when not set"
    );

    let depth_before_noop = srv.session.undo_depth();
    let noop = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":101,"method":"tools/call","params":{"name":"update_node","arguments":{"node_id":2}}}"#,
            None,
        )
        .unwrap();
    assert_eq!(
        noop["result"]["isError"], true,
        "an update with no field is refused"
    );
    assert_eq!(
        noop["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );
    assert_eq!(srv.session.undo_depth(), depth_before_noop);

    // Schema-advertised `null` values on set_typography (volume_id: null, patch: null) work cleanly.
    let noop_typo = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "volume_id": null, "patch": null }),
            None,
        )
        .expect("set_typography with null volume_id and patch");
    assert_eq!(noop_typo["volume_id"], 1);

    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };
    let tp = srv
        .dispatch_tool(
            "export_test_print",
            &json!({ "volume_id": 1, "page": 1, "imposed_sheet": true }),
            Some(&http_ctx),
        )
        .expect("export_test_print over HTTP");
    assert_eq!(tp["imposed_sheet"], true);
    assert!(tp["bytes"].as_u64().unwrap_or(0) > 100);
    assert!(tp["download_url"].as_str().unwrap().contains("/api/files/"));
    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_export_test_print_is_identical_before_and_after_compile_book() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    let chapter = |id: u32, text: &str| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text(text.repeat(20))])],
        children: Vec::new(),
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Cache Parity".into(),
            ..Default::default()
        },
        tree: vec![
            chapter(1, "First chapter text. "),
            chapter(2, "Second chapter text. "),
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    let (tmp, host) = temp_mcp_host("test-print-cache");
    let mut srv = McpServer::with_host(host, false);
    srv.session.load_project_archive(&archive).unwrap();

    let export = |srv: &mut McpServer, tag: &str, imposed_sheet: bool| -> Vec<u8> {
        let path = tmp.join(format!("{tag}-{imposed_sheet}.pdf"));
        let path_str = path.to_str().unwrap();
        srv.dispatch_tool(
            "export_test_print",
            &json!({ "volume_id": 1, "page": 1, "imposed_sheet": imposed_sheet, "output_path": path_str }),
            None,
        )
        .expect("export_test_print over stdio");
        fs::read(&path).unwrap()
    };
    let before = [
        export(&mut srv, "before", false),
        export(&mut srv, "before", true),
    ];
    srv.dispatch_tool("compile_book", &json!({ "volume_id": 1 }), None)
        .expect("compile_book");
    let after = [
        export(&mut srv, "after", false),
        export(&mut srv, "after", true),
    ];
    assert!(
        before == after,
        "export_test_print must print volume page 1 before and after compile_book"
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_replace_book_asset_and_export_book_assets_zip_roundtrip() {
    use quire_core::model::{AssetId, AssetStore, Block, LiteraryNode, NodeId, NodeKind, Work};

    // Valid 1x1 red PNG.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xde, 0x00, 0x00, 0x00, 0x0c, 0x49, 0x44, 0x41, 0x54, 0x08, 0xd7, 0x63, 0xf8,
        0xcf, 0xc0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xdd, 0x8d, 0xb0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
    ];
    const SVG_BYTES: &[u8] =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='120' height='80'><rect width='120' height='80'/></svg>";

    let (tmp, host) = temp_mcp_host("replace-export-images");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let asset_id = AssetId("OEBPS/images/plate-01.png".into());
    let mut assets = AssetStore::default();
    assets.insert(asset_id.0.clone(), "image/png", TINY_PNG.to_vec());

    let work = Work {
        metadata: quire_core::model::WorkMetadata {
            title: "Gallery Test".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(7),
            kind: NodeKind::Chapter,
            title: "Chapter Seven".into(),
            blocks: vec![Block::Image {
                asset_id: asset_id.clone(),
                alt: "Plate 1".into(),
                caption: None,
            }],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let archive =
        quire_core::archive::export_project_archive(&quire_core::model::Project::from_work(work))
            .expect("export test archive");
    srv.session
        .load_project_archive(&archive)
        .expect("load test archive");

    // inspect_images reports used_in_node_ids accurately.
    let inspected = srv
        .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
        .expect("inspect_images");
    assert_eq!(inspected[0]["used_in_node_ids"], json!([7]));
    assert_eq!(inspected[0]["mime"], "image/png");

    assert_eq!(inspected[0]["dpi_cap_eligible"], true);
    let caps = srv
        .dispatch_tool("set_image_dpi_caps", &json!({"enabled": false}), None)
        .unwrap();
    assert_eq!(caps, json!({"changed": 1, "eligible": 1}));
    for args in [json!({}), json!({"enabled": true, "volume_id": 1})] {
        assert!(
            srv.dispatch_tool("set_image_dpi_caps", &args, None)
                .is_err()
        );
    }

    // Replace over HTTP via upload_id with SVG payload.
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };
    let (upload_id, _) = files
        .put(
            &http_ctx.session_id,
            "plate-01.svg",
            "image/svg+xml",
            SVG_BYTES,
        )
        .expect("store upload");
    let replaced = srv
        .dispatch_tool(
            "replace_book_asset",
            &json!({
                "asset_id": asset_id.0,
                "upload_id": upload_id,
                "filename": "plate-01.svg"
            }),
            Some(&http_ctx),
        )
        .expect("replace_book_asset via HTTP upload_id");
    assert_eq!(replaced["mime"], "image/svg+xml");
    assert_eq!(replaced["severity"], "ok");
    assert_eq!(replaced["used_in_node_ids"], json!([7]));

    let caps = srv
        .dispatch_tool(
            "set_image_dpi_caps",
            &json!({"enabled": true}),
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(caps, json!({"changed": 0, "eligible": 0}));

    // Export ZIP over HTTP returns download_url with Stored ZIP containing plate-01.svg.
    let zip_http = srv
        .dispatch_tool("export_book_assets_zip", &json!({}), Some(&http_ctx))
        .expect("export_book_assets_zip over HTTP");
    let dl_url = zip_http["download_url"]
        .as_str()
        .expect("download_url over HTTP");
    let dl_id = dl_url.rsplit('/').next().expect("download id");
    let (_, zip_bytes) = files
        .read_bytes_for_session(dl_id, &http_ctx.session_id)
        .expect("stored zip download");
    assert!(zip_bytes.starts_with(b"PK\x03\x04"), "valid ZIP header");
    assert!(
        zip_bytes
            .windows(b"plate-01.svg".len())
            .any(|w| w == b"plate-01.svg"),
        "ZIP must match updated .svg extension"
    );
    assert!(
        zip_bytes.windows(SVG_BYTES.len()).any(|w| w == SVG_BYTES),
        "Stored ZIP must contain exact replaced SVG bytes"
    );

    // Export ZIP over stdio with output_path writes file to disk.
    let disk_zip = tmp.join("all-illustrations.zip");
    let zip_stdio = srv
        .dispatch_tool(
            "export_book_assets_zip",
            &json!({ "output_path": disk_zip.to_string_lossy() }),
            None,
        )
        .expect("export_book_assets_zip over stdio");
    assert_eq!(
        zip_stdio["output_path"],
        disk_zip.to_string_lossy().as_ref()
    );
    assert_eq!(zip_stdio["asset_count"], 1);
    assert_eq!(zip_stdio["bytes"], zip_bytes.len());
    assert_eq!(fs::read(&disk_zip).unwrap(), zip_bytes);

    // Replace over stdio via host path back to PNG, then verify undo/redo.
    let png_path = tmp.join("replacement.png");
    fs::write(&png_path, TINY_PNG).unwrap();
    let replaced_png = srv
        .dispatch_tool(
            "replace_book_asset",
            &json!({
                "asset_id": asset_id.0,
                "path": png_path.to_string_lossy()
            }),
            None,
        )
        .expect("replace_book_asset via stdio path");
    assert_eq!(replaced_png["mime"], "image/png");
    assert_eq!(replaced_png["width_px"], 1);

    let undone = srv.dispatch_tool("undo", &json!({}), None).expect("undo");
    assert_eq!(undone["reverted_action"], "replace_book_asset");
    let after_undo = srv
        .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
        .unwrap();
    assert_eq!(after_undo[0]["mime"], "image/svg+xml");

    let redone = srv.dispatch_tool("redo", &json!({}), None).expect("redo");
    assert_eq!(redone["reapplied_action"], "replace_book_asset");
    let after_redo = srv
        .dispatch_tool("inspect_images", &json!({ "volume_id": 1 }), None)
        .unwrap();
    assert_eq!(after_redo[0]["mime"], "image/png");

    // Unknown fields are strictly rejected on both tools.
    assert!(
        srv.dispatch_tool(
            "replace_book_asset",
            &json!({ "asset_id": asset_id.0, "base64_data": "QUFB", "bogus": true }),
            None,
        )
        .is_err()
    );
    assert!(
        srv.dispatch_tool("export_book_assets_zip", &json!({ "bogus": true }), None)
            .is_err()
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_read_chapter_markup_edit_block_alignment_and_undo_redo_roundtrip() {
    let (tmp, host) = temp_mcp_host("markup-align");
    let mut srv = McpServer::with_host(host, false);
    let work = quire_core::model::Work {
        metadata: quire_core::model::WorkMetadata {
            title: "Markup MCP Test".into(),
            ..Default::default()
        },
        tree: vec![quire_core::model::LiteraryNode {
            id: quire_core::model::NodeId(1),
            kind: quire_core::model::NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![quire_core::model::Block::paragraph(vec![
                quire_core::model::Inline::Text("Start typo ".into()),
                quire_core::model::Inline::Emphasis(vec![quire_core::model::Inline::Text(
                    "italic".into(),
                )]),
                quire_core::model::Inline::Text(" end typo.".into()),
            ])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let archive =
        quire_core::archive::export_project_archive(&quire_core::model::Project::from_work(work))
            .unwrap();
    srv.session.load_project_archive(&archive).unwrap();

    // 1. Default read_chapter omits markup and inlines for token economy.
    let plain_ch = srv
        .dispatch_tool("read_chapter", &json!({ "node_id": 1 }), None)
        .expect("plain read_chapter");
    assert_eq!(plain_ch["blocks"][0]["text"], "Start typo italic end typo.");
    assert!(plain_ch["blocks"][0].get("markup").is_none());
    assert!(plain_ch["blocks"][0].get("inlines").is_none());

    // 2. Opt-in format='markup' + include_inlines=true returns canonical markup and AST alongside plain text.
    let rich_ch = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup", "include_inlines": true }),
            None,
        )
        .expect("rich read_chapter");
    assert_eq!(rich_ch["blocks"][0]["text"], "Start typo italic end typo.");
    assert_eq!(
        rich_ch["blocks"][0]["markup"],
        "Start typo <i>italic</i> end typo."
    );
    assert_eq!(rich_ch["blocks"][0]["inlines"].as_array().unwrap().len(), 3);

    // 3. Multi-point plain edit around untouched <i> preserves italics with zero warnings.
    let multi = srv
        .dispatch_tool(
            "edit_block",
            &json!({
                "node_id": 1,
                "block_index": 0,
                "new_text": "Start fixed italic end fixed."
            }),
            None,
        )
        .expect("multi-point plain edit");
    assert_eq!(multi["changed"], true);
    assert!(multi.get("warnings").is_none());
    let after_multi = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert_eq!(
        after_multi["blocks"][0]["markup"],
        "Start fixed <i>italic</i> end fixed."
    );

    // 4. Atomic markup + alignment edit.
    let markup_edit = srv
        .dispatch_tool(
            "edit_block",
            &json!({
                "node_id": 1,
                "block_index": 0,
                "format": "markup",
                "new_text": "Hello <b>bold</b> and <i>italic</i><fn>note</fn>",
                "align": "center"
            }),
            None,
        )
        .expect("markup + align edit");
    assert_eq!(markup_edit["changed"], true);
    let after_markup = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert_eq!(
        after_markup["blocks"][0]["markup"],
        "Hello <b>bold</b> and <i>italic</i><fn>note</fn>"
    );
    assert_eq!(after_markup["blocks"][0]["align"], "center");

    // 5. Invalid markup fails cleanly without mutating text, align, or undo depth.
    let bad = srv
        .dispatch_tool(
            "edit_block",
            &json!({
                "node_id": 1,
                "block_index": 0,
                "format": "markup",
                "new_text": "Hello <strong>alias</strong>",
                "align": "right"
            }),
            None,
        )
        .expect_err("non-canonical strong tag must be rejected");
    assert!(bad.structured.message.contains("<b>"));
    let unchanged = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert_eq!(unchanged["blocks"][0]["align"], "center");

    // 6. Alignment-only reset to inherit + undo/redo round-trip.
    let reset = srv
        .dispatch_tool(
            "edit_block",
            &json!({
                "node_id": 1,
                "block_index": 0,
                "align": "inherit"
            }),
            None,
        )
        .expect("align-only reset");
    assert_eq!(reset["changed"], true);
    let after_reset = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert!(after_reset["blocks"][0].get("align").is_none());

    // Undo reset -> back to center; undo markup edit -> back to multi-point edit; redo both.
    srv.dispatch_tool("undo", &json!({}), None).unwrap();
    let after_undo1 = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert_eq!(after_undo1["blocks"][0]["align"], "center");

    srv.dispatch_tool("undo", &json!({}), None).unwrap();
    let after_undo2 = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert!(after_undo2["blocks"][0].get("align").is_none());
    assert_eq!(
        after_undo2["blocks"][0]["markup"],
        "Start fixed <i>italic</i> end fixed."
    );

    srv.dispatch_tool("redo", &json!({}), None).unwrap();
    srv.dispatch_tool("redo", &json!({}), None).unwrap();
    let after_redos = srv
        .dispatch_tool(
            "read_chapter",
            &json!({ "node_id": 1, "format": "markup" }),
            None,
        )
        .unwrap();
    assert!(after_redos["blocks"][0].get("align").is_none());
    assert_eq!(
        after_redos["blocks"][0]["markup"],
        "Hello <b>bold</b> and <i>italic</i><fn>note</fn>"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_proof_book_walk_every_action_errors_and_undo_to_zero() {
    use super::encode_base64;
    use std::io::Write;
    use std::path::{Path, PathBuf};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn collect(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read proof-book dir")
            .map(|e| e.expect("dir entry"))
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let p = entry.path();
            if p.is_dir() {
                collect(root, &p, out);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, p));
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/e2e/fixtures/proof-book");
    let mut files = Vec::new();
    collect(&root, &root, &mut files);
    files.sort_by(|(a, _), (b, _)| {
        let a_is = a == "mimetype";
        let b_is = b == "mimetype";
        b_is.cmp(&a_is).then_with(|| a.cmp(b))
    });
    let mut epub_buf = std::io::Cursor::new(Vec::new());
    {
        let mut zw = ZipWriter::new(&mut epub_buf);
        for (rel, path) in &files {
            let data = fs::read(path).expect("read fixture file");
            let opts = if rel == "mimetype" {
                SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
            } else {
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)
            };
            zw.start_file(rel, opts).expect("start zip file");
            zw.write_all(&data).expect("write zip entry");
        }
        zw.finish().expect("finish zip");
    }

    let (tmp, host) = temp_mcp_host("proof-book-walk");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let call = |srv: &mut McpServer, name: &str, args: Value| -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        });
        let resp = srv
            .handle_message(&req.to_string(), None)
            .expect("tools/call answers");
        assert!(resp.get("error").is_none(), "{name} protocol error: {resp}");
        resp["result"].clone()
    };

    // 1. Import the Proof Book via `import_source` (base64).
    let imported = call(
        &mut srv,
        "import_source",
        json!({
            "filename": "proof-book.epub",
            "base64_data": encode_base64(&epub_buf.into_inner())
        }),
    );
    assert_eq!(imported["isError"], false, "{imported}");

    let structure_res = call(&mut srv, "inspect_structure", json!({}));
    assert_eq!(structure_res["isError"], false, "{structure_res}");
    let structure: Value =
        serde_json::from_str(structure_res["content"][0]["text"].as_str().unwrap()).unwrap();
    let nodes = structure["tree"].as_array().expect("tree array");
    assert_eq!(nodes.len(), 14);

    // 2. Read every node via `read_chapter` with `format: "markup"`.
    let mut prose_id = None;
    let mut inlines_id = None;
    for node in nodes {
        let nid = node["id"].as_u64().unwrap();
        let title = node["title"].as_str().unwrap();
        if title == "1. Plain Prose" {
            prose_id = Some(nid);
        } else if title == "2. Every Inline" {
            inlines_id = Some(nid);
        }
        let ch = call(
            &mut srv,
            "read_chapter",
            json!({ "node_id": nid, "offset": 0, "limit": 200, "format": "markup" }),
        );
        assert_eq!(ch["isError"], false, "read_chapter {title}: {ch}");
        let body: Value = serde_json::from_str(ch["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(body["blocks"].is_array());
    }
    let prose_id = prose_id.expect("1. Plain Prose");
    let inlines_id = inlines_id.expect("2. Every Inline");

    // 3. One call of each text tool: edit_block (plain), edit_block (markup),
    //    delete_blocks, replace_text, smart_typography.
    let e_plain = call(
        &mut srv,
        "edit_block",
        json!({
            "node_id": prose_id,
            "block_index": 2,
            "new_text": "QP-012 edited"
        }),
    );
    assert_eq!(e_plain["isError"], false, "{e_plain}");

    let e_markup = call(
        &mut srv,
        "edit_block",
        json!({
            "node_id": inlines_id,
            "block_index": 1,
            "format": "markup",
            "new_text": "QP-031 Paste is applied <i>very thinly</i>, from the centre outward."
        }),
    );
    assert_eq!(e_markup["isError"], false, "{e_markup}");

    let e_del = call(
        &mut srv,
        "delete_blocks",
        json!({
            "node_id": prose_id,
            "block_indices": [6]
        }),
    );
    assert_eq!(e_del["isError"], false, "{e_del}");

    let e_replace = call(
        &mut srv,
        "replace_text",
        json!({
            "find": "thread",
            "replace": "twine",
            "case_sensitive": true,
            "dry_run": false
        }),
    );
    assert_eq!(e_replace["isError"], false, "{e_replace}");

    let e_smart = call(
        &mut srv,
        "smart_typography",
        json!({
            "dry_run": false
        }),
    );
    assert_eq!(e_smart["isError"], false, "{e_smart}");

    // 4. Refused edit (scene_break at 1. Plain Prose [5]) carries `_meta.quire_error`.
    let refused = call(
        &mut srv,
        "edit_block",
        json!({
            "node_id": prose_id,
            "block_index": 5,
            "new_text": "should fail"
        }),
    );
    assert_eq!(refused["isError"], true, "{refused}");
    assert_eq!(refused["_meta"]["quire_error"]["code"], "invalid_input");

    // 5. Undo all 5 edits back to depth 0, then verify undo at depth 0 fails cleanly with `_meta.quire_error`.
    for step in (0..5).rev() {
        let u = call(&mut srv, "undo", json!({}));
        assert_eq!(u["isError"], false, "undo step {step}: {u}");
        let body: Value = serde_json::from_str(u["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["remaining_undo_depth"].as_u64(), Some(step));
    }
    let empty_undo = call(&mut srv, "undo", json!({}));
    assert_eq!(empty_undo["isError"], true, "{empty_undo}");
    assert!(
        empty_undo["_meta"]["quire_error"]["code"]
            .as_str()
            .is_some_and(|c| !c.is_empty()),
        "empty undo must populate _meta.quire_error"
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_set_typography_chapter_heading_hooks_schema_and_execution() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    let (tmp, host) = temp_mcp_host("heading-hooks");
    let mut srv = McpServer::with_host(host, false);

    let tools = crate::mcp::schema::tool_definitions(crate::mcp::McpTransport::Stdio);
    let set_typo = tools
        .as_array()
        .expect("tools array")
        .iter()
        .find(|t| t["name"] == "set_typography")
        .expect("set_typography tool");
    let patch_props = &set_typo["inputSchema"]["properties"]["patch"]["properties"];
    assert!(patch_props.get("chapter_heading_font").is_some());
    assert!(patch_props.get("chapter_heading_ornament_asset").is_some());
    assert!(
        patch_props
            .get("chapter_heading_ornament_position")
            .is_some()
    );
    assert!(
        patch_props
            .get("chapter_heading_ornament_height_mm")
            .is_some()
    );

    let work = Work {
        metadata: WorkMetadata {
            title: "Heading Hooks MCP".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Opening paragraph for heading hooks MCP test.".into(),
            )])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    srv.session.load_project_archive(&archive).unwrap();

    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 10"><path d="M0 5 H40"/></svg>"#;
    srv.session
        .add_custom_asset("mcp-flourish", "image/svg+xml", svg.to_vec())
        .unwrap();

    let updated = srv
        .dispatch_tool(
            "set_typography",
            &json!({
                "volume_id": 1,
                "patch": {
                    "chapter_heading_font": "DejaVu Serif",
                    "chapter_heading_ornament_asset": "mcp-flourish",
                    "chapter_heading_ornament_position": "above",
                    "chapter_heading_ornament_height_mm": 11.5
                }
            }),
            None,
        )
        .expect("set chapter heading hooks");
    assert_eq!(updated["layout"]["chapter_heading_font"], "DejaVu Serif");
    assert_eq!(
        updated["layout"]["chapter_heading_ornament_asset"],
        "mcp-flourish"
    );
    assert_eq!(
        updated["layout"]["chapter_heading_ornament_position"],
        "above"
    );
    assert_eq!(
        updated["layout"]["chapter_heading_ornament_height_mm"],
        11.5
    );

    let cleared = srv
        .dispatch_tool(
            "set_typography",
            &json!({
                "volume_id": 1,
                "patch": {
                    "chapter_heading_font": null,
                    "chapter_heading_ornament_asset": null
                }
            }),
            None,
        )
        .expect("clear chapter heading hooks");
    assert!(
        cleared["layout"].get("chapter_heading_font").is_none()
            || cleared["layout"]["chapter_heading_font"].is_null()
    );
    assert!(
        cleared["layout"]
            .get("chapter_heading_ornament_asset")
            .is_none()
            || cleared["layout"]["chapter_heading_ornament_asset"].is_null()
    );

    let _ = fs::remove_dir_all(&tmp);
}

/// The ornament settings of title, divider and end pages reach the printed page through MCP: its
/// preview draws the ornament and the rule, a patch keeps what it omits, `null` clears the
/// ornament, a value outside its range is refused, and a reset restores the page in one step.
#[test]
fn mcp_set_typography_styles_title_divider_and_end_pages_and_reset_settings_restores_them() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    let (tmp, host) = temp_mcp_host("page-ornaments");
    let mut srv = McpServer::with_host(host, false);
    let work = Work {
        metadata: WorkMetadata {
            title: "Ornament MCP".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part One".into(),
            blocks: Vec::new(),
            children: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Opening.".into())])],
                children: Vec::new(),
            }],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    srv.session.load_project_archive(&archive).unwrap();
    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 10"><path d="M0 5 H40"/></svg>"#;
    srv.session
        .add_custom_asset("mcp-fleuron", "image/svg+xml", svg.to_vec())
        .unwrap();

    // A new book prints a rule on its dividers and its end page.
    for (page, field, node, default_rule) in [
        ("title_page", "title_page_ornament", None, false),
        ("divider_page", "divider_ornament", Some(10), true),
        ("end_page", "end_page_ornament", None, true),
    ] {
        let patch = |srv: &mut McpServer, change: Value| {
            let patch = Map::from_iter([(field.to_string(), change)]);
            srv.dispatch_tool(
                "set_typography",
                &json!({ "volume_id": 1, "patch": patch }),
                None,
            )
        };
        // The images and stroked lines drawn on the page.
        let drawn = |srv: &mut McpServer| {
            let preview = srv
                .dispatch_tool(
                    "preview_chapter",
                    &json!({ "volume_id": 1, "node_id": node, "page_kind": page }),
                    None,
                )
                .expect("page preview");
            let svg = preview["svgs"][0].as_str().expect("page SVG").to_owned();
            (
                svg.matches("<image ").count(),
                svg.matches("stroke=").count(),
            )
        };
        let plain = (0, usize::from(default_rule));
        assert_eq!(drawn(&mut srv), plain, "{page}");

        let settings = json!({
            "asset": "mcp-fleuron", "position": "behind", "height_mm": 32.5, "opacity": 0.4,
            "gap_mm": 0.0, "show_rule": !default_rule
        });
        let styled = patch(&mut srv, settings.clone()).expect("ornament patch");
        assert_eq!(styled["layout"][field], settings);
        assert_eq!(drawn(&mut srv), (1, usize::from(!default_rule)), "{page}");

        let refused = patch(&mut srv, json!({ "gap_mm": 20.5 })).expect_err("a gap past its range");
        let range = refused.structured.range.expect("typed range");
        assert_eq!((range.min, range.max), (0.0, 20.0));
        let unknown = patch(&mut srv, json!({ "width_mm": 5 })).expect_err("an unknown setting");
        assert_eq!(unknown.structured.code, "invalid_input");

        let cleared = patch(&mut srv, json!({ "asset": null })).expect("clear");
        let left = &cleared["layout"][field];
        assert!(left.get("asset").is_none_or(Value::is_null));
        assert_eq!(left["height_mm"], 32.5);
        assert_eq!(drawn(&mut srv), (0, usize::from(!default_rule)), "{page}");

        let settings = srv
            .dispatch_tool("get_volume_settings", &json!({ "volume_id": 1 }), None)
            .unwrap();
        let changed = settings["non_default"]["typography"].clone();
        assert_eq!(changed, json!([field]));
        srv.dispatch_tool(
            "reset_settings",
            &json!({ "volume_id": 1, "typography": changed }),
            None,
        )
        .expect("reset the page's settings");
        assert_eq!(drawn(&mut srv), plain, "{page}");
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_import_source_supports_markdown_plaintext_html_and_matches_wasm_registry() {
    use super::encode_base64;

    assert_eq!(
        crate::mcp::tools::full_importer_registry().supported_formats(),
        vec!["epub", "docx", "html", "md", "txt", "pdf"]
    );

    let (tmp, host) = temp_mcp_host("wave4c-import-source");
    let mut srv = McpServer::with_host(host, false);

    // 1. Markdown (.md)
    let md = "---\ntitle: MCP Markdown\nauthor: Binder\n---\n\n# Chapter 1\n\nAlpha.\n\n# Chapter 2\n\nBeta.\n";
    let md_report = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(md.as_bytes()),
                "filename": "book.md"
            }),
            None,
        )
        .expect("import .md over MCP");
    assert_eq!(md_report["source_kind"], "epub");
    assert_eq!(md_report["source_format"], "markdown");
    assert_eq!(md_report["title"], "MCP Markdown");
    assert_eq!(md_report["chapter_count"], 2);

    // 2. Plain text (.txt) without headings -> single chapter + actionable notice
    let txt = "First line\nwrapped line.\n\nSecond paragraph.";
    let txt_report = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(txt.as_bytes()),
                "filename": "Field Notes.txt"
            }),
            None,
        )
        .expect("import .txt over MCP");
    assert_eq!(txt_report["source_kind"], "epub");
    assert_eq!(txt_report["source_format"], "plain_text");
    assert_eq!(txt_report["title"], "Field Notes");
    assert_eq!(txt_report["chapter_count"], 1);
    assert!(
        txt_report["structured_import_warnings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["detail"]["kind"] == "import_no_headings_single_chapter")
    );

    // 3. Standalone HTML (.html) with AO3 preface + 2 chapters
    let html = r#"<!DOCTYPE html><html><head><title>AO3 Work</title><meta name="author" content="Fan Writer"></head><body><div id="preface"><p>Tags and summary.</p></div><div id="chapters"><h2>Chapter 1</h2><p>One.</p><h2>Chapter 2</h2><p>Two.</p></div></body></html>"#;
    let html_report = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(html.as_bytes()),
                "filename": "ao3-work.html"
            }),
            None,
        )
        .expect("import .html over MCP");
    assert_eq!(html_report["source_kind"], "epub");
    assert_eq!(html_report["source_format"], "html");
    assert_eq!(html_report["title"], "AO3 Work");
    assert_eq!(html_report["chapter_count"], 2);
    assert_eq!(html_report["total_nodes"], 3);

    // 4. Reject OLE2 .doc cleanly with structured error code
    let ole2 = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    let doc_err = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(&ole2),
                "filename": "legacy.doc"
            }),
            None,
        )
        .expect_err("OLE2 .doc must be rejected");
    assert!(doc_err.structured.message.contains("legacy binary .doc"));

    let _ = fs::remove_dir_all(&tmp);
}

fn build_minimal_docx(title: &str, chapters: &[(&str, &str)]) -> Vec<u8> {
    use std::io::{Cursor, Write as _};
    use zip::write::SimpleFileOptions;

    let mut body = String::new();
    for (heading, para) in chapters {
        body.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t>{heading}</w:t></w:r></w:p>\
             <w:p><w:r><w:t>{para}</w:t></w:r></w:p>"
        ));
    }
    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    let styles_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style>
</w:styles>"#;
    let core_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title></cp:coreProperties>"#
    );
    let root_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/>
</Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rSt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"#;
    let ct = r#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#;

    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default();
        for (path, data) in [
            ("[Content_Types].xml", ct.as_bytes()),
            ("_rels/.rels", root_rels.as_bytes()),
            ("docProps/core.xml", core_xml.as_bytes()),
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/styles.xml", styles_xml.as_bytes()),
            ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ] {
            zw.start_file(path, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn mcp_docx_combine_http_stored_bundle_and_append_manuscript() {
    use super::encode_base64;
    use std::io::{Cursor, Write as _};
    use zip::write::SimpleFileOptions;

    let (tmp, host) = temp_mcp_host("wave4d-docx-combine");
    let mut srv = McpServer::with_host(host, false);

    // 1. Single `.docx` import over MCP.
    let docx = build_minimal_docx(
        "Word Draft",
        &[
            ("Opening", "First sentence."),
            ("Closing", "Last sentence."),
        ],
    );
    let docx_report = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(&docx),
                "filename": "draft.docx"
            }),
            None,
        )
        .expect("import .docx over MCP");
    assert_eq!(docx_report["source_format"], "docx");
    assert_eq!(docx_report["title"], "Word Draft");
    assert_eq!(docx_report["chapter_count"], 2);

    // 2. Multi-file combine via `files` mixing `.docx`, `.md`, and `.html`.
    let md = "# Interlude\n\nMiddle scene.\n";
    let html = "<!doctype html><html><head><title>Finale</title></head><body><h1>Finale</h1><p>End.</p></body></html>";
    let combined = srv
        .dispatch_tool(
            "import_manuscripts",
            &json!({
                "files": [
                    { "base64_data": encode_base64(&docx), "filename": "01-draft.docx" },
                    { "base64_data": encode_base64(md.as_bytes()), "filename": "02-interlude.md" },
                    { "base64_data": encode_base64(html.as_bytes()), "filename": "03-finale.html" }
                ],
                "combine_mode": "wrap_as_parts",
                "title": "Combined Anthology"
            }),
            None,
        )
        .expect("combine mixed files over MCP");
    assert_eq!(combined["source_format"], "combined");
    assert_eq!(combined["title"], "Combined Anthology");
    assert_eq!(combined["chapter_count"], 4);

    // 3. Dedicated `append_manuscript` appends without renumbering and supports Undo/Redo.
    let before_nodes = combined["tree"].as_array().unwrap().clone();
    let bonus = "# Bonus Epilogue\n\nExtra words.\n";
    let appended = srv
        .dispatch_tool(
            "append_manuscript",
            &json!({
                "base64_data": encode_base64(bonus.as_bytes()),
                "filename": "bonus.md",
                "new_volume_title": "Bonus Booklet"
            }),
            None,
        )
        .expect("append_manuscript over MCP");
    assert_eq!(appended["chapter_count"], 5);
    assert_eq!(appended["volumes"].as_array().unwrap().len(), 2);
    assert_eq!(appended["volumes"][1]["title"], "Bonus Booklet");
    let after_nodes = appended["tree"].as_array().unwrap();
    for (idx, prev) in before_nodes.iter().enumerate() {
        assert_eq!(
            after_nodes[idx]["id"], prev["id"],
            "pre-existing NodeId must never change"
        );
    }

    // Undo restores exact 4 chapters & 1 volume cleanly.
    let _ = srv
        .dispatch_tool("undo", &json!({}), None)
        .expect("undo append");
    let after_undo = srv
        .dispatch_tool("inspect_structure", &json!({}), None)
        .expect("inspect after undo");
    assert_eq!(after_undo["chapter_count"], 4);
    assert_eq!(after_undo["volumes"].as_array().unwrap().len(), 1);

    // `import_manuscripts` takes exactly one of `files` or a bundle; `import_source` one file.
    for args in [
        json!({}),
        json!({ "files": [], "bundle_path": "batch.zip" }),
    ] {
        let err = srv
            .dispatch_tool("import_manuscripts", &args, None)
            .expect_err("import_manuscripts needs exactly one source");
        assert!(err.contains("exactly one of 'files'"), "{err:?}");
    }
    let err = srv
        .dispatch_tool("import_source", &json!({ "files": [] }), None)
        .expect_err("import_source takes one file");
    assert!(err.contains("unknown argument 'files'"), "{err:?}");

    // 4. HTTP Stored `.zip` batch combine (> 8 loose files -> 10 files packed into 1 Stored ZIP
    // with `0000-manifest.json`), AND verify HTTP `bundle_path` is strictly refused!
    let files_store = std::sync::Arc::new(crate::files::FileStore::new().expect("filestore"));
    let http_ctx = HttpContext {
        files: files_store.clone(),
        base_url: "http://127.0.0.1:4123".into(),
        session_id: "sess-wave4d".into(),
        skip_file_output: false,
    };

    let path_err = srv
        .dispatch_tool(
            "import_manuscripts",
            &json!({ "bundle_path": "/etc/passwd" }),
            Some(&http_ctx),
        )
        .expect_err("HTTP must reject bundle_path");
    assert_eq!(path_err.structured.code, "invalid_input");

    let mut manifest_entries = Vec::new();
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for i in 1..=10usize {
            let entry_name = format!("f{:03}.bin", i - 1);
            let filename = format!("{i:02}-part.md");
            manifest_entries.push(json!({ "entry": entry_name, "filename": filename }));
            let md_body = format!("# Part {i}\n\nParagraph for part {i}.\n");
            zw.start_file(&entry_name, opts).unwrap();
            zw.write_all(md_body.as_bytes()).unwrap();
        }
        let manifest_json = serde_json::to_vec(&json!({ "files": manifest_entries })).unwrap();
        zw.start_file("0000-manifest.json", opts).unwrap();
        zw.write_all(&manifest_json).unwrap();
        zw.finish().unwrap();
    }
    let bundle_bytes = cursor.into_inner();
    let (bundle_token, _) = files_store
        .put(
            "sess-wave4d",
            "combine-batch.zip",
            "application/zip",
            &bundle_bytes,
        )
        .expect("upload bundle");

    let batch_report = srv
        .dispatch_tool(
            "import_manuscripts",
            &json!({
                "bundle_upload_id": bundle_token,
                "combine_mode": "flat",
                "title": "Ten Part Serial"
            }),
            Some(&http_ctx),
        )
        .expect("HTTP Stored-ZIP bundle combine succeeds");
    assert_eq!(batch_report["source_format"], "combined");
    assert_eq!(batch_report["title"], "Ten Part Serial");
    assert_eq!(batch_report["chapter_count"], 10);

    // 5. Reject `append_manuscript` on pre-typeset PDF project cleanly (`unsupported_for_pdf`).
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .expect("generate calibration pdf");
    let _ = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(&pdf_bytes),
                "filename": "typeset.pdf"
            }),
            None,
        )
        .expect("import pdf");
    let pdf_append_err = srv
        .dispatch_tool(
            "append_manuscript",
            &json!({
                "base64_data": encode_base64(bonus.as_bytes()),
                "filename": "bonus.md"
            }),
            None,
        )
        .expect_err("append_manuscript must fail on PDF");
    assert_eq!(pdf_append_err.structured.code, "unsupported_for_pdf");

    // 6. Missing filename on base64 DOCX in `files[]` sniffs cleanly by magic bytes,
    //    and missing upload_id preserves its original structured error code (not `invalid_input`).
    let anon_docx_report = srv
        .dispatch_tool(
            "import_manuscripts",
            &json!({
                "files": [
                    { "base64_data": encode_base64(&docx) }
                ]
            }),
            None,
        )
        .expect("extension-less base64 DOCX in files[] must sniff cleanly");
    assert_eq!(anon_docx_report["source_format"], "combined");
    assert_eq!(anon_docx_report["chapter_count"], 2);

    fs::create_dir_all(&tmp).expect("create temp dir");
    let io_err = srv
        .dispatch_tool(
            "import_manuscripts",
            &json!({
                "files": [
                    { "path": tmp.to_string_lossy() }
                ]
            }),
            None,
        )
        .expect_err("directory path in files[] must fail with io_error");
    assert_eq!(
        io_err.structured.code, "io_error",
        "files[] resolution error must preserve original QuireError code: {:?}",
        io_err.structured
    );

    files_store.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_export_manuscript_http_stdio_and_pdf_gating() {
    use super::encode_base64;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};

    let (tmp, host) = temp_mcp_host("wave4e-export");
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-w4e".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    // Load a clean Markdown manuscript.
    let md = "# Chapter One\n\nOpening paragraph for exit door verification.\n";
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(md.as_bytes()),
            "filename": "book.md"
        }),
        Some(&http_ctx),
    )
    .expect("import markdown");

    // 1. Over HTTP, `output_path` is rejected with structured error.
    let blocked = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":701,"method":"tools/call","params":{"name":"export_manuscript","arguments":{"format":"epub","output_path":"/tmp/out.epub"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(blocked["result"]["isError"], true);
    assert_eq!(
        blocked["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );
    assert!(
        blocked["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("disabled over HTTP")
    );

    // 2. Over HTTP, all 4 formats return `download_url`, `filename`, `mime_type`, and valid bytes.
    for (fmt, exp_ext, magic) in [
        ("epub", "epub", b"PK\x03\x04".as_slice()),
        ("docx", "docx", b"PK\x03\x04".as_slice()),
        ("markdown", "md", b"---\n".as_slice()),
        ("typst_bundle", "zip", b"PK\x03\x04".as_slice()),
    ] {
        let res = srv
            .dispatch_tool(
                "export_manuscript",
                &json!({ "format": fmt }),
                Some(&http_ctx),
            )
            .unwrap_or_else(|e| panic!("export {fmt} over HTTP failed: {}", e.structured.message));
        assert_eq!(res["format"], fmt);
        assert_eq!(res["filename_ext"], exp_ext);
        let url = res["download_url"].as_str().expect("download_url");
        let tok = url.rsplit('/').next().unwrap();
        let entry = files
            .get_for_session(tok, "quire-w4e")
            .expect("stored file");
        let bytes = fs::read(&entry.path).expect("read stored file");
        assert!(
            bytes.starts_with(magic),
            "{fmt} bytes did not start with expected magic"
        );
        assert_eq!(res["bytes"].as_u64().unwrap() as usize, bytes.len());
        assert!(
            res.get("byte_length").is_none(),
            "export_manuscript should report bytes without duplicate byte_length"
        );
    }

    // 3. Over stdio, `output_path` is required and writes bytes directly to disk.
    let stdio_err = srv
        .dispatch_tool("export_manuscript", &json!({ "format": "markdown" }), None)
        .expect_err("stdio without output_path must fail");
    assert!(
        stdio_err
            .structured
            .message
            .contains("output_path is required")
    );
    let out_md = tmp.join("exported.md");
    let stdio_ok = srv
        .dispatch_tool(
            "export_manuscript",
            &json!({ "format": "markdown", "output_path": out_md.to_string_lossy() }),
            None,
        )
        .expect("stdio export markdown");
    assert_eq!(stdio_ok["filename_ext"], "md");
    assert!(fs::read_to_string(&out_md).unwrap().contains("Chapter One"));

    // Both transports hand `include_book_layout` to core, which uses it for `.docx` alone.
    for (fmt, format, ext) in [
        ("docx", ExportManuscriptFormat::Docx, "docx"),
        ("epub", ExportManuscriptFormat::Epub, "epub"),
        ("markdown", ExportManuscriptFormat::Markdown, "md"),
        ("typst_bundle", ExportManuscriptFormat::TypstBundle, "zip"),
    ] {
        let stamp = "2026-12-22T00:00:00Z";
        let [clean, laid_out] = [false, true].map(|include_book_layout| {
            let args = ExportManuscriptArgs {
                include_book_layout,
                modified_utc: Some(stamp.into()),
                ..ExportManuscriptArgs::new(format)
            };
            srv.session.export_manuscript(&args).expect("export").bytes
        });
        assert_eq!(clean != laid_out, fmt == "docx", "{fmt}");

        let mut args = json!({ "format": fmt, "include_book_layout": true, "modified_utc": stamp });
        let over_http = srv
            .dispatch_tool("export_manuscript", &args, Some(&http_ctx))
            .expect("export a book layout over HTTP");
        let url = over_http["download_url"].as_str().expect("download_url");
        let stored = files
            .get_for_session(url.rsplit('/').next().unwrap(), "quire-w4e")
            .expect("stored file");
        assert!(
            fs::read(&stored.path).unwrap() == laid_out,
            "{fmt} over HTTP"
        );

        let path = tmp.join(format!("layout.{ext}"));
        args["output_path"] = json!(path.to_string_lossy());
        srv.dispatch_tool("export_manuscript", &args, None)
            .expect("export a book layout over stdio");
        assert!(fs::read(&path).unwrap() == laid_out, "{fmt} over stdio");
    }

    // 3b. Over stdio, writing a Markdown `.zip` image bundle to a `.md` path fails cleanly with InvalidInput.
    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let mut img_work = quire_core::model::Work::default();
    img_work.metadata.title = "Illustrated MD".into();
    img_work
        .assets
        .insert("fig1", "image/png", TINY_PNG.to_vec());
    let img_ch = quire_core::model::LiteraryNode {
        id: quire_core::model::NodeId(1),
        kind: quire_core::model::NodeKind::Chapter,
        title: "Gallery".into(),
        blocks: vec![quire_core::model::Block::Image {
            asset_id: quire_core::model::AssetId("fig1".into()),
            alt: "Figure 1".into(),
            caption: None,
        }],
        children: Vec::new(),
    };
    img_work.tree.push(img_ch);
    img_work.next_node_id = Some(2);
    let img_archive = quire_core::archive::export_project_archive(
        &quire_core::model::Project::from_work(img_work),
    )
    .expect("archive with image");
    srv.session
        .load_project_archive(&img_archive)
        .expect("load illustrated project");

    let wrong_md = tmp.join("should_not_exist.md");
    let ext_err = srv
        .dispatch_tool(
            "export_manuscript",
            &json!({
                "format": "markdown",
                "bundle_images": true,
                "output_path": wrong_md.to_string_lossy()
            }),
            None,
        )
        .expect_err("writing .zip Markdown bundle to .md output_path must fail");
    assert_eq!(ext_err.structured.code, "invalid_input");
    assert!(
        ext_err.structured.message.contains(".zip")
            && ext_err.structured.message.contains("bundle_images: false"),
        "error should explain .zip or bundle_images: false: {}",
        ext_err.structured.message
    );
    assert!(
        !wrong_md.exists(),
        "mismatched output_path must not be created on disk"
    );
    let right_zip = tmp.join("illustrated.zip");
    let zip_ok = srv
        .dispatch_tool(
            "export_manuscript",
            &json!({
                "format": "markdown",
                "bundle_images": true,
                "output_path": right_zip.to_string_lossy()
            }),
            None,
        )
        .expect("writing .zip Markdown bundle to .zip output_path succeeds");
    assert_eq!(zip_ok["filename_ext"], "zip");
    assert!(fs::read(&right_zip).unwrap().starts_with(b"PK\x03\x04"));

    // 4. On a PDF project, `export_manuscript` returns `_meta.quire_error.code == "unsupported_for_pdf"`.
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(&pdf_bytes),
            "filename": "book.pdf"
        }),
        Some(&http_ctx),
    )
    .expect("import pdf");
    let pdf_err = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":702,"method":"tools/call","params":{"name":"export_manuscript","arguments":{"format":"epub"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(pdf_err["result"]["isError"], true);
    assert_eq!(
        pdf_err["result"]["_meta"]["quire_error"]["code"],
        "unsupported_for_pdf"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_presets_http_stdio_and_pdf_parity() {
    use super::encode_base64;
    let (tmp, host) = temp_mcp_host("craft-preset");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    // Load a small Markdown book over HTTP via base64.
    let md_src = b"# Opening\n\nFirst chapter prose for preset export.\n";
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(md_src),
            "filename": "book.md"
        }),
        Some(&http_ctx),
    )
    .expect("import markdown");
    srv.dispatch_tool(
        "set_typography",
        &json!({ "volume_id": 1, "patch": { "trim_width_mm": 135.0, "font_size_pt": 11.5 } }),
        Some(&http_ctx),
    )
    .expect("tweak typography");
    srv.dispatch_tool(
        "set_imposition",
        &json!({ "volume_id": 1, "patch": { "format": "quarto", "sheets_per_signature": 3, "paper_caliper_mm": 0.14 } }),
        Some(&http_ctx),
    )
    .expect("tweak imposition");

    // 1. Over HTTP, both `output_path` (export) and `path` (apply) MUST be rejected with `_meta.quire_error`.
    let http_export_path_err = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":801,"method":"tools/call","params":{"name":"export_preset","arguments":{"output_path":"/tmp/blocked.quire-preset.json"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(http_export_path_err["result"]["isError"], true);
    assert_eq!(
        http_export_path_err["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    let http_apply_path_err = srv
        .handle_message(
            r#"{"jsonrpc":"2.0","id":802,"method":"tools/call","params":{"name":"apply_preset","arguments":{"path":"/tmp/blocked.quire-preset.json"}}}"#,
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(http_apply_path_err["result"]["isError"], true);
    assert_eq!(
        http_apply_path_err["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    // 2. HTTP export returns preset JSON and a `/api/files/` download_url.
    let exported_http = srv
        .dispatch_tool(
            "export_preset",
            &json!({ "name": "House A5 Quarto" }),
            Some(&http_ctx),
        )
        .expect("export preset over HTTP");
    let preset_json = exported_http["preset_json"]
        .as_str()
        .expect("preset_json string")
        .to_string();
    assert!(
        exported_http["download_url"]
            .as_str()
            .unwrap()
            .contains("/api/files/")
    );
    assert_eq!(
        exported_http["bytes"].as_u64().unwrap() as usize,
        preset_json.len()
    );
    assert!(
        exported_http.get("byte_length").is_none(),
        "export_preset reports bytes"
    );

    // Inspection must use the same defaults on both transports and preserve
    // the current print job, even when inspecting a different paper format.
    let settings = |srv: &mut McpServer| {
        srv.dispatch_tool("get_volume_settings", &json!({ "volume_id": 1 }), None)
            .unwrap()
    };
    let before = settings(&mut srv);
    for transport in [None, Some(&http_ctx)] {
        let recipe = srv
            .dispatch_tool(
                "inspect_preset",
                &json!({ "preset_json": preset_json }),
                transport,
            )
            .unwrap();
        assert_eq!(
            recipe["preset"],
            serde_json::from_str::<serde_json::Value>(&preset_json).unwrap()
        );
        let sparse = json!({"schema_version": 1, "imposition":{"format": "octavo"}});
        let response = srv
            .dispatch_tool(
                "inspect_preset",
                &json!({ "preset_json": sparse.to_string() }),
                transport,
            )
            .unwrap();
        assert_eq!(response["preset"]["imposition"]["format"], "octavo");
        assert!(response["preset"]["imposition"]["sheet_width_mm"].is_number());
        for tool in ["inspect_preset", "apply_preset"] {
            let foreign = json!({"schema_version": 1, "name": "Ink", "inks": ["black"]});
            let req = json!({
                "jsonrpc": "2.0", "id": 803, "method": "tools/call",
                "params": { "name": tool, "arguments": { "preset_json": foreign.to_string() } }
            });
            let reply = srv.handle_message(&req.to_string(), transport).unwrap();
            assert_eq!(
                reply["result"]["_meta"]["quire_error"]["code"],
                "invalid_input"
            );
        }
        assert_eq!(settings(&mut srv), before);
    }

    // 3. Stdio export writes `.quire-preset.json` to disk, and stdio apply reads it via `path`.
    let preset_file = tmp.join("house.quire-preset.json");
    srv.dispatch_tool(
        "export_preset",
        &json!({
            "name": "Stdio House",
            "output_path": preset_file.to_string_lossy()
        }),
        None,
    )
    .expect("stdio export preset");
    assert!(preset_file.exists());

    // Open a fresh book and apply via `path` over stdio.
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(b"# Fresh Book\n\nDefault settings.\n"),
            "filename": "fresh.md"
        }),
        None,
    )
    .expect("import fresh book");
    let applied_stdio = srv
        .dispatch_tool(
            "apply_preset",
            &json!({
                "path": preset_file.to_string_lossy()
            }),
            None,
        )
        .expect("stdio apply preset by path");
    assert_eq!(applied_stdio["preset_name"], "Stdio House");
    assert_eq!(applied_stdio["pdf_imposition_only"], false);
    let view = srv.session.get_volume_settings(1).unwrap();
    assert_eq!(view.layout.trim_width_mm, 135.0);
    assert_eq!(
        view.imposition.format,
        quire_core::model::ImpositionFormat::Quarto
    );

    // 4. Apply over HTTP via `upload_id` and `preset_json`, including PDF imposition-only parity.
    let (upload_id, _) = files
        .put(
            "quire-test",
            "house.quire-preset.json",
            "application/json",
            preset_json.as_bytes(),
        )
        .expect("stage preset upload");
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(&pdf_bytes),
            "filename": "press.pdf"
        }),
        Some(&http_ctx),
    )
    .expect("import pdf");
    let applied_pdf = srv
        .dispatch_tool(
            "apply_preset",
            &json!({ "upload_id": upload_id }),
            Some(&http_ctx),
        )
        .expect("apply preset via upload_id on PDF");
    assert_eq!(applied_pdf["pdf_imposition_only"], true);
    let pdf_view = srv.session.get_volume_settings(1).unwrap();
    assert_eq!(
        pdf_view.imposition.format,
        quire_core::model::ImpositionFormat::Quarto
    );
    assert_eq!(pdf_view.paper_caliper_mm, 0.14);

    // Inline `preset_json` and `base64_data` both work over HTTP too.
    let applied_inline = srv
        .dispatch_tool(
            "apply_preset",
            &json!({ "preset_json": preset_json }),
            Some(&http_ctx),
        )
        .expect("apply preset inline on PDF");
    assert_eq!(applied_inline["pdf_imposition_only"], true);

    let applied_b64 = srv
        .dispatch_tool(
            "apply_preset",
            &json!({
                "base64_data": encode_base64(preset_json.as_bytes()),
                "filename": "house.quire-preset.json"
            }),
            Some(&http_ctx),
        )
        .expect("apply preset via base64_data on PDF");
    assert_eq!(applied_b64["pdf_imposition_only"], true);

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_replace_manuscript_stage_apply_discard_and_guards() {
    use super::encode_base64;
    let (tmp, host) = temp_mcp_host("replace-source");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    let v1_md = b"# Chapter One\n\nOriginal prose.\n\n# Chapter Two\n\nSecond prose.\n";
    let v2_md = b"# Chapter One\n\nRevised prose.\n\n# Chapter Two\n\nUpdated second prose.\n\n# Chapter Three\n\nBrand new chapter.\n";
    let v2_path = tmp.join("v2.md");
    fs::write(&v2_path, v2_md).unwrap();

    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(v1_md),
            "filename": "v1.md"
        }),
        Some(&http_ctx),
    )
    .expect("import v1");
    srv.dispatch_tool(
        "set_typography",
        &json!({ "volume_id": 1, "patch": { "trim_width_mm": 132.0 } }),
        Some(&http_ctx),
    )
    .expect("set custom trim");

    // 1. Over HTTP, `path` is blocked with `_meta.quire_error.code == "invalid_input"`.
    let http_path_err = srv
        .handle_message(
            &serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": 901,
                "method": "tools/call",
                "params": {
                    "name": "stage_replace_manuscript",
                    "arguments": { "path": v2_path.to_string_lossy() }
                }
            }))
            .unwrap(),
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(http_path_err["result"]["isError"], true);
    assert_eq!(
        http_path_err["result"]["_meta"]["quire_error"]["code"],
        "invalid_input"
    );

    // 2. Stage via HTTP `upload_id`, test `discard`, then re-stage and test stale version guard!
    let (upload_id, _) = files
        .put("quire-test", "v2.md", "text/markdown", v2_md)
        .expect("stage upload");
    let staged = srv
        .dispatch_tool(
            "stage_replace_manuscript",
            &json!({ "upload_id": upload_id }),
            Some(&http_ctx),
        )
        .expect("stage replace over HTTP");
    assert_eq!(staged["before_chapters"], 2);
    assert_eq!(staged["after_chapters"], 3);
    assert_eq!(staged["matched_chapters"], 2);

    let staged_id = staged["stage_id"].as_str().unwrap().to_string();
    let stale_discard = srv
        .dispatch_tool(
            "discard_staged",
            &json!({ "kind": "manuscript", "id": "stale-stage-id" }),
            Some(&http_ctx),
        )
        .expect("stale id discard must succeed with discarded: false");
    assert_eq!(stale_discard["discarded"], false);
    assert_eq!(stale_discard["kind"], "manuscript");

    let discarded = srv
        .dispatch_tool(
            "discard_staged",
            &json!({ "kind": "manuscript", "id": staged_id }),
            Some(&http_ctx),
        )
        .expect("discard staged replace by id");
    assert_eq!(discarded["discarded"], true);

    // Re-stage over stdio via `path`.
    let staged_stdio = srv
        .dispatch_tool(
            "stage_replace_manuscript",
            &json!({ "path": v2_path.to_string_lossy() }),
            None,
        )
        .expect("stage replace over stdio");
    let stage_id = staged_stdio["stage_id"].as_str().unwrap().to_string();
    let state_version = staged_stdio["state_version"].as_u64().unwrap();
    let source_digest = staged_stdio["source_digest"].as_str().unwrap().to_string();

    // Wrong expected_state_version -> `_meta.quire_error.code == "stale_preview"`.
    let stale_err = srv
        .handle_message(
            &serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": 902,
                "method": "tools/call",
                "params": {
                    "name": "apply_replace_manuscript",
                    "arguments": {
                        "stage_id": stage_id,
                        "expected_state_version": state_version + 10,
                        "source_digest": source_digest
                    }
                }
            }))
            .unwrap(),
            None,
        )
        .unwrap();
    assert_eq!(stale_err["result"]["isError"], true);
    assert_eq!(
        stale_err["result"]["_meta"]["quire_error"]["code"],
        "stale_preview"
    );

    // Exact apply commits v2 while preserving trim_width_mm == 132.0!
    let applied = srv
        .dispatch_tool(
            "apply_replace_manuscript",
            &json!({
                "stage_id": stage_id,
                "expected_state_version": state_version,
                "source_digest": source_digest
            }),
            None,
        )
        .expect("apply replace over stdio");
    assert_eq!(applied["chapter_count"], 3);
    assert_eq!(
        srv.session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .trim_width_mm,
        132.0
    );

    // 3. On a PDF project, `stage_replace_manuscript` returns `unsupported_for_pdf`.
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(&pdf_bytes),
            "filename": "press.pdf"
        }),
        Some(&http_ctx),
    )
    .expect("import pdf");
    let pdf_err = srv
        .handle_message(
            &serde_json::to_string(&json!({
                "jsonrpc": "2.0",
                "id": 903,
                "method": "tools/call",
                "params": {
                    "name": "stage_replace_manuscript",
                    "arguments": {
                        "base64_data": encode_base64(v2_md),
                        "filename": "v2.md"
                    }
                }
            }))
            .unwrap(),
            Some(&http_ctx),
        )
        .unwrap();
    assert_eq!(pdf_err["result"]["isError"], true);
    assert_eq!(
        pdf_err["result"]["_meta"]["quire_error"]["code"],
        "unsupported_for_pdf"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_replace_manuscript_positional_review_rows_default_drop_and_keep_migrates() {
    use super::encode_base64;
    let (tmp, host) = temp_mcp_host("replace-review");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let v1_md = b"# Chapter One\n\nOriginal prose.\n\n# Chapter Two\n\nSecond prose.\n";
    let v2_md =
        b"# Chapter One\n\nOriginal prose.\n\n# The Second Act\n\nRewritten opening lines.\n";
    srv.dispatch_tool(
        "import_source",
        &json!({ "base64_data": encode_base64(v1_md), "filename": "v1.md" }),
        None,
    )
    .expect("import v1");
    let leaf_id = |srv: &McpServer, title: &str| {
        srv.session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .find(|n| n.title == title)
            .map(|n| n.id)
    };
    let old_id = leaf_id(&srv, "Chapter Two").expect("Chapter Two leaf");
    srv.dispatch_tool(
        "update_node",
        &json!({ "node_id": old_id.0, "excluded": true }),
        None,
    )
    .expect("exclude Chapter Two");

    let stage = |srv: &mut McpServer, extra: Value| {
        let mut args = json!({
            "base64_data": encode_base64(v2_md),
            "filename": "v2.md"
        });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        srv.dispatch_tool("stage_replace_manuscript", &args, None)
            .expect("stage replace")
    };

    // A renamed and rewritten chapter carrying an exclusion is only a positional candidate.
    let dropped = stage(&mut srv, json!({}));
    let rows = dropped["review_rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["kind"], "chapter_override");
    assert_eq!(rows[0]["decision"], "drop");
    assert_eq!(rows[0]["evidence"], "positional_only");
    assert_eq!(rows[0]["old_label"], "Chapter Two");
    assert_eq!(rows[0]["candidate_new_label"], "The Second Act");
    assert_eq!(dropped["matched_chapters"], 1);
    assert_eq!(dropped["matched_by_position_fallback"], 0);
    let row_id = rows[0]["row_id"].as_str().unwrap().to_string();

    let kept = stage(
        &mut srv,
        json!({ "match_overrides": { row_id.clone(): "keep" } }),
    );
    let rows = kept["review_rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["row_id"], row_id.as_str());
    assert_eq!(rows[0]["decision"], "keep");
    assert_eq!(kept["matched_chapters"], 2);
    assert_eq!(kept["matched_by_position_fallback"], 1);
    assert_eq!(kept["options"]["match_overrides"][&row_id], "keep");

    // Review decisions belong to the stage; apply and discard take only the stage handle.
    for (name, mut args) in [
        (
            "apply_replace_manuscript",
            json!({
                "stage_id": kept["stage_id"],
                "expected_state_version": kept["state_version"],
                "source_digest": kept["source_digest"]
            }),
        ),
        (
            "discard_staged",
            json!({ "kind": "manuscript", "id": kept["stage_id"] }),
        ),
    ] {
        args["match_overrides"] = json!({ row_id.clone(): "keep" });
        let err = srv
            .handle_message(
                &serde_json::to_string(&json!({
                    "jsonrpc": "2.0",
                    "id": 904,
                    "method": "tools/call",
                    "params": { "name": name, "arguments": args }
                }))
                .unwrap(),
                None,
            )
            .unwrap();
        assert_eq!(err["result"]["isError"], true, "{name}");
        assert_eq!(
            err["result"]["_meta"]["quire_error"]["code"], "invalid_input",
            "{name}"
        );
    }

    srv.dispatch_tool(
        "apply_replace_manuscript",
        &json!({
            "stage_id": kept["stage_id"],
            "expected_state_version": kept["state_version"],
            "source_digest": kept["source_digest"]
        }),
        None,
    )
    .expect("apply kept review row");
    assert_eq!(leaf_id(&srv, "The Second Act"), Some(old_id));
    assert_eq!(leaf_id(&srv, "Chapter Two"), None);
    let project = srv.session.project().unwrap();
    assert!(!project.included_leaf_ids().contains(&old_id));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_preview_chapter_inline_svg_skips_file_store_writes() {
    use super::encode_base64;
    let (tmp, host) = temp_mcp_host("inline-svg-store");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    let md = b"# Chapter One\n\nA short chapter for SVG preview testing.\n";
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(md),
            "filename": "book.md"
        }),
        Some(&http_ctx),
    )
    .expect("import md");

    // Inline SVG preview over HTTP returns inline markup and MUST NOT write files into FileStore.
    let inline_res = srv
        .dispatch_tool(
            "preview_chapter",
            &json!({
                "node_id": 1,
                "format": "svg",
                "inline_svg": true
            }),
            Some(&http_ctx),
        )
        .expect("inline svg preview");
    assert!(inline_res["svgs"].is_array());
    assert!(inline_res["page_download_urls"].is_null());
    assert_eq!(
        files.revoke_session("quire-test"),
        0,
        "inline_svg=true preview must not write temp files into FileStore"
    );

    // Non-inline SVG preview over HTTP still writes downloadable SVG files into FileStore.
    let url_res = srv
        .dispatch_tool(
            "preview_chapter",
            &json!({
                "node_id": 1,
                "format": "svg",
                "inline_svg": false
            }),
            Some(&http_ctx),
        )
        .expect("downloadable svg preview");
    let urls = url_res["page_download_urls"]
        .as_array()
        .expect("download URLs array");
    assert!(!urls.is_empty());
    assert_eq!(files.revoke_session("quire-test"), urls.len());

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

/// Every literary importer either applies a chosen structure policy (its structure decision
/// records that policy) or reports exactly one typed notice that it did not. None drops it
/// silently, and a combined import keeps each file's notice. A policy it applies to a source
/// that lacks one of the policy's levels stays applied and reports exactly one notice naming
/// the levels the source has, unless the source has no headings at all, which its own notice
/// already says.
#[test]
fn every_importer_applies_or_reports_the_structure_policy() {
    use quire_core::diagnostics::{ImportSplitRule, StructuredWarning, WarningDetail};
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat, docx, epub};
    use quire_core::importer::budget::{ImportContentBudget, ImportWarningLog};
    use quire_core::importer::zip_io::ZipBudget;
    use quire_core::importer::{
        CombineOptions, ImportContext, Importer, MarkdownImporter, SniffedSource, StructurePolicy,
    };
    use quire_core::model::Project;
    use quire_core::session::QuireSession;

    const POLICIES: [StructurePolicy; 5] = [
        StructurePolicy::Auto,
        StructurePolicy::H1PartsH2Chapters,
        StructurePolicy::H1Chapters,
        StructurePolicy::H2Chapters,
        StructurePolicy::SingleChapter,
    ];
    let md = "# Part One\n\n## Opening\n\nAlpha text.\n\n## Middle\n\nBeta text.\n\n\
              # Part Two\n\n## Close\n\nGamma text.\n";
    let html = "<!DOCTYPE html><html><head><title>Book</title></head><body>\
                <h1>Part One</h1><h2>Opening</h2><p>Alpha text.</p><h2>Middle</h2>\
                <p>Beta text.</p><h1>Part Two</h1><h2>Close</h2><p>Gamma text.</p>\
                </body></html>";
    // The same text with only level 1 headings, only level 2 headings, and no headings.
    let flat_md = "# Opening\n\nAlpha text.\n\n# Middle\n\nBeta text.\n";
    let lower_md = "## Opening\n\nAlpha text.\n\n## Middle\n\nBeta text.\n";
    let plain_md = "Alpha text.\n\nBeta text.\n";
    let page = |body: &str| {
        format!("<!DOCTYPE html><html><head><title>Book</title></head><body>{body}</body></html>")
    };
    let flat_html = page("<h1>Opening</h1><p>Alpha text.</p><h1>Middle</h1><p>Beta text.</p>");
    let lower_html = page("<h2>Opening</h2><p>Alpha text.</p><h2>Middle</h2><p>Beta text.</p>");
    let plain_html = page("<p>Alpha text.</p><p>Beta text.</p>");
    let export = |source: &str| {
        let project = Project::from_work(MarkdownImporter.import(source.as_bytes()).unwrap());
        let epub = epub::export_epub(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Epub),
        )
        .unwrap()
        .bytes;
        let docx = docx::export_docx(
            &project,
            &ExportManuscriptArgs::new(ExportManuscriptFormat::Docx),
        )
        .unwrap()
        .bytes;
        (epub, docx)
    };
    let (epub_bytes, docx_bytes) = export(md);
    let (flat_epub, flat_docx) = export(flat_md);
    // The same EPUB with no contents list: its package names no navigation document.
    let untocked_epub = {
        use std::io::{Read, Write};
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&epub_bytes)).unwrap();
        let mut out = std::io::Cursor::new(Vec::new());
        let mut zw = zip::ZipWriter::new(&mut out);
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).unwrap();
            let name = entry.name().unwrap().to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            if name.ends_with(".opf") {
                let opf = String::from_utf8(data).unwrap();
                assert!(opf.contains(r#" properties="nav""#));
                data = opf.replace(r#" properties="nav""#, "").into_bytes();
            }
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file(name, opts).unwrap();
            zw.write_all(&data).unwrap();
        }
        zw.finish().unwrap();
        out.into_inner()
    };
    // Each source with the levels it has: heading levels, or contents-list levels in an EPUB.
    // A `.txt` file knows only `# ` headings, so its `## ` lines are text.
    let sources: [(&str, &[u8], &[u8]); 17] = [
        ("book.md", md.as_bytes(), &[1, 2]),
        ("book.txt", md.as_bytes(), &[1]),
        ("book.html", html.as_bytes(), &[1, 2]),
        ("book.epub", &epub_bytes, &[1, 2]),
        ("untocked.epub", &untocked_epub, &[1, 2]),
        ("book.docx", &docx_bytes, &[1, 2]),
        ("flat.md", flat_md.as_bytes(), &[1]),
        ("lower.md", lower_md.as_bytes(), &[2]),
        ("plain.md", plain_md.as_bytes(), &[]),
        ("flat.txt", flat_md.as_bytes(), &[1]),
        ("lower.txt", lower_md.as_bytes(), &[]),
        ("flat.html", flat_html.as_bytes(), &[1]),
        ("lower.html", lower_html.as_bytes(), &[2]),
        ("plain.html", plain_html.as_bytes(), &[]),
        ("flat.epub", &flat_epub, &[1]),
        ("flat.docx", &flat_docx, &[1]),
        ("plain.txt", plain_md.as_bytes(), &[]),
    ];

    let is_not_applied = |w: &StructuredWarning| {
        matches!(
            w.detail,
            Some(
                WarningDetail::EpubStructurePolicyIgnored
                    | WarningDetail::EpubStructurePolicyWithoutToc
                    | WarningDetail::HtmlStructurePolicyIgnored
            )
        )
    };

    let levels_notice = |w: &StructuredWarning| match &w.detail {
        Some(WarningDetail::ImportPolicyLevelsMissing { present_levels, .. }) => {
            Some(present_levels.clone())
        }
        _ => None,
    };

    let registry = crate::mcp::tools::full_importer_registry();
    let mut formats_seen = Vec::new();
    for (filename, bytes, levels) in sources {
        let Ok(SniffedSource::Literary(importer)) = registry.sniff(Some(filename), bytes) else {
            panic!("{filename} must sniff as a literary source");
        };
        formats_seen.push(importer.format_id());
        for policy in POLICIES {
            let mut content_budget = ImportContentBudget::new();
            let mut zip_budget = ZipBudget::new();
            let mut warnings = ImportWarningLog::new();
            let mut ctx = ImportContext {
                filename: Some(filename),
                structure_policy: policy,
                content_budget: &mut content_budget,
                zip_budget: &mut zip_budget,
                warnings: &mut warnings,
            };
            let work = importer
                .import_with_context(bytes, &mut ctx)
                .unwrap_or_else(|e| panic!("{filename} with {policy:?}: {e}"));
            let all_warnings = warnings.into_structured_vec();
            let level_notices: Vec<Vec<u8>> =
                all_warnings.iter().filter_map(levels_notice).collect();
            let no_headings = all_warnings.iter().any(|w| {
                matches!(
                    w.detail,
                    Some(WarningDetail::ImportNoHeadingsSingleChapter { .. })
                )
            });
            let notices: Vec<WarningDetail> = all_warnings
                .into_iter()
                .filter(is_not_applied)
                .filter_map(|w| w.detail)
                .collect();
            let not_applied = notices.len();
            // An EPUB notice names what set the chapters, which the decision records too.
            let split_rule = work.structure_decision.as_ref().map(|d| d.split_rule);
            for notice in &notices {
                let toc_rule = matches!(
                    split_rule,
                    Some(
                        ImportSplitRule::EpubTocChapters | ImportSplitRule::EpubTocPartsAndChapters
                    )
                );
                match notice {
                    WarningDetail::EpubStructurePolicyIgnored => assert!(
                        toc_rule,
                        "{filename} with {policy:?}: the notice says the contents list set the \
                         chapters, the decision records {split_rule:?}"
                    ),
                    WarningDetail::EpubStructurePolicyWithoutToc => assert!(
                        !toc_rule,
                        "{filename} with {policy:?}: the notice says there is no contents \
                         list, the decision records {split_rule:?}"
                    ),
                    _ => {}
                }
            }
            let recorded = work.structure_decision.as_ref().map(|d| d.policy);
            let applied = recorded == Some(policy);
            let lacks_level = applied
                && !levels.is_empty()
                && policy.split_levels().iter().any(|l| !levels.contains(l));
            let expected_levels = if lacks_level {
                vec![levels.to_vec()]
            } else {
                Vec::new()
            };
            assert_eq!(
                level_notices, expected_levels,
                "{filename} with {policy:?}: a missing level is reported once, with the levels \
                 the source has"
            );
            assert!(
                level_notices.is_empty() || !no_headings,
                "{filename} with {policy:?}: one notice says there are no headings"
            );
            if policy == StructurePolicy::Auto {
                assert_eq!(
                    not_applied, 0,
                    "{filename}: Auto never reports a skipped policy"
                );
                assert!(
                    recorded.is_none_or(|p| p == StructurePolicy::Auto),
                    "{filename}: Auto records Auto, got {recorded:?}"
                );
            } else if applied {
                assert_eq!(
                    not_applied, 0,
                    "{filename} with {policy:?}: an applied policy reports nothing"
                );
            } else {
                assert_eq!(
                    not_applied, 1,
                    "{filename} with {policy:?}: a policy not applied reports exactly one notice \
                     (decision recorded {recorded:?})"
                );
                assert!(
                    recorded.is_none_or(|p| p == StructurePolicy::Auto),
                    "{filename} with {policy:?}: a skipped policy records the Auto rule that ran"
                );
            }

            // Combined with a Markdown file that applies every policy, the source keeps its own
            // notice, attributed to it.
            let report = QuireSession::new()
                .import_manuscripts_with_registry(
                    &registry,
                    vec![
                        (filename.to_string(), bytes.to_vec()),
                        ("tail.md".to_string(), md.as_bytes().to_vec()),
                    ],
                    CombineOptions {
                        structure_policy: policy,
                        ..CombineOptions::default()
                    },
                )
                .unwrap_or_else(|e| panic!("combine {filename} with {policy:?}: {e}"));
            let combined_levels: Vec<_> = report
                .structured_import_warnings
                .iter()
                .filter(|w| levels_notice(w).is_some())
                .collect();
            assert_eq!(
                combined_levels.len(),
                level_notices.len(),
                "combine {filename} with {policy:?} keeps the file's own missing-level notice"
            );
            assert!(
                combined_levels
                    .iter()
                    .all(|w| w.source_file.as_deref() == Some(filename)),
                "combine {filename} with {policy:?} attributes the missing-level notice to its file"
            );
            let combined: Vec<_> = report
                .structured_import_warnings
                .iter()
                .filter(|w| is_not_applied(w))
                .collect();
            assert_eq!(
                combined.len(),
                not_applied,
                "combine {filename} with {policy:?} keeps exactly the file's own notice"
            );
            assert!(
                combined
                    .iter()
                    .all(|w| w.source_file.as_deref() == Some(filename)),
                "combine {filename} with {policy:?} attributes the notice to its file"
            );
        }
    }
    formats_seen.sort_unstable();
    formats_seen.dedup();
    assert_eq!(formats_seen, ["docx", "epub", "html", "md", "txt"]);
}

#[test]
fn mcp_structure_policy_decision_and_merge_split_round_trip() {
    use super::encode_base64;

    let (tmp, host) = temp_mcp_host("structure-policy-merge-split");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);

    // 1. Explicit `structure_policy: "single_chapter"` keeps headings inside one chapter and
    //    records an observable `structure_decision` on the import & inspect reports.
    let md = b"# One\n\nAlpha.\n\n## Sub Section\n\nBeta.\n\n# \n\nGamma.\n";
    let imported = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(md),
                "filename": "book.md",
                "structure_policy": "single_chapter"
            }),
            None,
        )
        .expect("import with single_chapter policy");
    assert_eq!(imported["tree"].as_array().unwrap().len(), 1);
    assert_eq!(imported["structure_decision"]["policy"], "single_chapter");
    assert_eq!(imported["structure_decision"]["chapter_count"], 1);

    // 2. Default `auto` policy splits H1 chapters, preserving canonical empty title `""` and
    //    localized `display_title` while counting untitled chapters on `structure_decision`.
    let auto_imported = srv
        .dispatch_tool(
            "import_source",
            &json!({
                "base64_data": encode_base64(md),
                "filename": "book.md"
            }),
            None,
        )
        .expect("import with auto policy");
    let tree = auto_imported["tree"].as_array().unwrap();
    assert_eq!(tree.len(), 2);
    assert_eq!(tree[0]["title"], "One");
    assert_eq!(tree[1]["title"], "");
    assert_eq!(tree[1]["display_title"], "Chapter 2");
    assert_eq!(auto_imported["structure_decision"]["untitled_chapters"], 1);

    let first_id = tree[0]["id"].as_u64().unwrap();
    let second_id = tree[1]["id"].as_u64().unwrap();

    // 3. `split_chapter` needs a non-empty block list and the current state version, refuses a
    //    block past the chapter, and splits cleanly at the `## Sub Section` heading (block 1).
    let version = auto_imported["state_version"].as_u64().unwrap();
    for (args, code) in [
        (
            json!({ "node_id": first_id, "block_indices": [1] }),
            "invalid_input",
        ),
        (
            json!({ "node_id": first_id, "block_indices": [], "expected_state_version": version }),
            "invalid_input",
        ),
        (
            json!({ "node_id": first_id, "block_indices": [99], "expected_state_version": version }),
            "invalid_input",
        ),
        (
            json!({ "node_id": first_id, "block_indices": [1], "expected_state_version": version + 1 }),
            "stale_preview",
        ),
    ] {
        let refused = srv
            .dispatch_tool("split_chapter", &args, None)
            .expect_err("a malformed or stale split must fail");
        assert_eq!(refused.structured.code, code, "{args}");
    }

    let split = srv
        .dispatch_tool(
            "split_chapter",
            &json!({
                "node_id": first_id,
                "block_indices": [1],
                "expected_state_version": version
            }),
            None,
        )
        .expect("split at the heading block");
    let created_id = split["created_node_ids"][0].as_u64().unwrap();
    assert_eq!(split["chapters"][1]["title"], "Sub Section");

    // 4. `merge_with_previous` merges the untitled chapter into the newly split chapter cleanly,
    //    and `undo` restores the exact pre-merge tree.
    let merged = srv
        .dispatch_tool(
            "merge_with_previous",
            &json!({
                "node_id": second_id
            }),
            None,
        )
        .expect("merge_with_previous");
    assert_eq!(merged["target_node_id"], created_id);
    assert_eq!(merged["merged_node_id"], second_id);

    let after_merge = srv
        .dispatch_tool("inspect_structure", &json!({}), None)
        .expect("inspect after merge");
    assert_eq!(after_merge["tree"].as_array().unwrap().len(), 2);

    srv.dispatch_tool("undo", &json!({}), None)
        .expect("undo merge");
    let after_undo = srv
        .dispatch_tool("inspect_structure", &json!({}), None)
        .expect("inspect after undo");
    assert_eq!(after_undo["tree"].as_array().unwrap().len(), 3);

    // 5. `apply_replace_manuscript` rejects `structure_policy`.
    let apply_reject = srv
        .dispatch_tool(
            "apply_replace_manuscript",
            &json!({
                "stage_id": "x",
                "expected_state_version": 1,
                "source_digest": "abc",
                "structure_policy": "h1_chapters"
            }),
            None,
        )
        .expect_err("apply must reject structure_policy");
    assert_eq!(apply_reject.structured.code, "invalid_input");

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_parity_tools_output_path_guards_http_omissions_and_corrupt_zip_surfacing() {
    use super::encode_base64;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;

    let (tmp, host) = temp_mcp_host("parity-tools-and-guards");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-parity".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    const TINY_PNG: &[u8] = &[
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, 0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let mut work = quire_core::model::Work::default();
    work.metadata.title = "Parity Book".into();
    work.assets.insert("plate1", "image/png", TINY_PNG.to_vec());
    work.tree.push(quire_core::model::LiteraryNode {
        id: quire_core::model::NodeId(1),
        kind: quire_core::model::NodeKind::Chapter,
        title: "Chapter One".into(),
        blocks: vec![
            quire_core::model::Block::Paragraph {
                content: vec![quire_core::model::Inline::Text("Body text.".into())],
                align: None,
            },
            quire_core::model::Block::Image {
                asset_id: quire_core::model::AssetId("plate1".into()),
                alt: "Plate 1".into(),
                caption: None,
            },
        ],
        children: Vec::new(),
    });
    work.next_node_id = Some(2);
    let archive =
        quire_core::archive::export_project_archive(&quire_core::model::Project::from_work(work))
            .unwrap();
    srv.session.load_project_archive(&archive).unwrap();

    // 1. preview_imposition works across front, back, and light_table views on literary projects.
    for view in ["front", "back", "light_table"] {
        let preview = srv
            .dispatch_tool(
                "preview_imposition",
                &json!({ "volume_id": 1, "view": view }),
                Some(&http_ctx),
            )
            .unwrap_or_else(|e| {
                panic!(
                    "preview_imposition ({view}) failed: {}",
                    e.structured.message
                )
            });
        assert!(preview["summary"]["pages_per_sheet"].as_u64().unwrap_or(0) >= 2);
        assert!(preview["plan"]["total_sheets"].as_u64().unwrap_or(0) >= 1);
        assert!(preview["sheet"].is_object());
        assert_eq!(preview["sig_index"], 0);
        assert_eq!(preview["sheet_index"], 0);
        if view == "light_table" {
            assert!(preview["light_table"].is_object());
        }
    }

    for transport in [None, Some(&http_ctx)] {
        for invalid in [
            json!({"sig_index": 100_001}),
            json!({"sheet_index": 100_001}),
            json!({"sheet_target": "innermost", "sheet_index": 0}),
            json!({"sheet_target": "innermost_of_largest", "sig_index": 0}),
        ] {
            let err = srv
                .dispatch_tool("preview_imposition", &invalid, transport)
                .expect_err("invalid or conflicting selection must not return a substitute");
            assert_eq!(err.structured.code, "invalid_input");
        }
    }

    // 2. export_book_asset works over HTTP (omitting output_path) and over stdio (writing file).
    let http_asset = srv
        .dispatch_tool(
            "export_book_asset",
            &json!({ "asset_id": "plate1" }),
            Some(&http_ctx),
        )
        .expect("HTTP export_book_asset");
    assert_eq!(http_asset["asset_id"], "plate1");
    assert_eq!(http_asset["mime"], "image/png");
    assert_eq!(
        http_asset["bytes"].as_u64().unwrap() as usize,
        TINY_PNG.len()
    );
    assert!(http_asset.get("output_path").is_none());
    let dl_tok = http_asset["download_url"]
        .as_str()
        .unwrap()
        .rsplit('/')
        .next()
        .unwrap()
        .to_string();
    let stored = files.get_for_session(&dl_tok, "quire-parity").unwrap();
    assert_eq!(fs::read(&stored.path).unwrap(), TINY_PNG);

    let stdio_asset_path = tmp.join("plate1.png");
    let stdio_asset = srv
        .dispatch_tool(
            "export_book_asset",
            &json!({
                "asset_id": "plate1",
                "output_path": stdio_asset_path.to_string_lossy()
            }),
            None,
        )
        .expect("stdio export_book_asset");
    assert_eq!(
        stdio_asset["bytes"].as_u64().unwrap() as usize,
        TINY_PNG.len()
    );
    assert_eq!(fs::read(&stdio_asset_path).unwrap(), TINY_PNG);

    // 3. HTTP tool responses omit output_path and written_paths.
    let http_preview = srv
        .dispatch_tool(
            "preview_chapter",
            &json!({ "volume_id": 1, "inline_svg": true }),
            Some(&http_ctx),
        )
        .expect("HTTP preview_chapter");
    assert!(http_preview.get("output_path").is_none());
    assert!(http_preview.get("written_paths").is_none());

    let http_zip = srv
        .dispatch_tool("export_book_assets_zip", &json!({}), Some(&http_ctx))
        .expect("HTTP export_book_assets_zip");
    assert!(http_zip.get("output_path").is_none());

    // 4. Stdio rejects empty or whitespace-only output_path with invalid_input without writing to CWD.
    for bad_path in ["", "   "] {
        let err = srv
            .dispatch_tool(
                "preview_chapter",
                &json!({ "volume_id": 1, "output_path": bad_path }),
                None,
            )
            .expect_err("empty output_path must fail over stdio");
        assert_eq!(err.structured.code, "invalid_input");
        assert!(
            err.structured.message.contains("output_path"),
            "unexpected error: {}",
            err.structured.message
        );
    }

    // 5. register_font with a ZIP containing a valid font and a corrupt entry surfaces skipped_corrupt_*.
    let mut zip_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut zip_buf);
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zw.start_file("good.ttf", opts).unwrap();
        zw.write_all(crate::assets::system_fonts::BUNDLED_LIBERATION_SERIF[0])
            .unwrap();
        zw.start_file("broken.ttf", opts).unwrap();
        zw.write_all(b"not a valid font file").unwrap();
        zw.finish().unwrap();
    }
    let reg = srv
        .dispatch_tool(
            "register_font",
            &json!({
                "base64_data": encode_base64(&zip_buf.into_inner()),
                "filename": "mixed.zip"
            }),
            Some(&http_ctx),
        )
        .expect(
            "register_font on mixed zip should succeed while reporting skipped corrupt entries",
        );
    assert_eq!(reg["skipped_corrupt_count"], 1);
    assert_eq!(reg["skipped_corrupt_names"], json!(["broken.ttf"]));

    // 6. close_project closes the open project, revokes HTTP files, and preserves session fonts.
    let closed = srv
        .dispatch_tool("close_project", &json!({}), Some(&http_ctx))
        .expect("close_project");
    assert_eq!(closed["closed"], true);
    assert!(
        files.get_for_session(&dl_tok, "quire-parity").is_none(),
        "close_project over HTTP must revoke session files"
    );
    let no_proj = srv
        .dispatch_tool("inspect_structure", &json!({}), Some(&http_ctx))
        .expect_err("inspect_structure after close_project must fail");
    assert_eq!(no_proj.structured.code, "no_project");

    // 7. preview_imposition also works on imported PDF projects.
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(&pdf_bytes),
            "filename": "typeset.pdf"
        }),
        Some(&http_ctx),
    )
    .expect("import pdf");
    let pdf_preview = srv
        .dispatch_tool(
            "preview_imposition",
            &json!({ "volume_id": 1, "view": "front" }),
            Some(&http_ctx),
        )
        .expect("preview_imposition on PDF project");
    assert!(pdf_preview["plan"]["total_sheets"].as_u64().unwrap_or(0) >= 1);
    assert!(
        pdf_preview["summary"]["pages_per_sheet"]
            .as_u64()
            .unwrap_or(0)
            >= 2
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_reset_settings_runs_the_core_reset_in_one_undo_step_and_skips_settings_at_default() {
    use super::encode_base64;
    use quire_core::command::{CoreCommand, ResetSettingsArgs};

    let (tmp, host) = temp_mcp_host("reset-settings");
    fs::create_dir_all(&tmp).unwrap();
    let mut srv = McpServer::with_host(host, false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };
    srv.dispatch_tool(
        "import_source",
        &json!({
            "base64_data": encode_base64(b"# One\n\nPlain prose for the reset.\n"),
            "filename": "book.md"
        }),
        Some(&http_ctx),
    )
    .expect("import markdown");
    srv.dispatch_tool(
        "set_imposition",
        &json!({ "patch": { "format": "octavo", "sheet_width_mm": 279.4, "sheet_height_mm": 215.9, "sheet_margin_mm": 8.0 } }),
        Some(&http_ctx),
    )
    .expect("change the sheet");
    let changed = srv
        .dispatch_tool(
            "set_typography",
            &json!({ "patch": { "margin_inner_mm": 12.0, "margin_outer_mm": 12.0, "margin_top_mm": 12.0, "margin_bottom_mm": 12.0 } }),
            Some(&http_ctx),
        )
        .expect("change the margins");
    assert_eq!(
        changed["non_default"],
        json!({
            "typography": ["margin_inner_mm", "margin_outer_mm", "margin_top_mm", "margin_bottom_mm"],
            "imposition": ["sheet_width_mm", "sheet_height_mm", "format", "sheet_margin_mm"],
        })
    );

    // The Studio's browser runtime sends the same core command to the same project.
    let archive = srv.session.export_project_archive().expect("archive");
    let mut studio = quire_core::session::QuireSession::new();
    studio.load_project_archive(&archive).expect("load archive");
    let names = |fields: &[&str]| fields.iter().map(|f| (*f).to_string()).collect();
    let expected = match studio
        .execute(CoreCommand::ResetSettings(ResetSettingsArgs {
            volume_id: 1,
            typography: names(&[
                "margin_inner_mm",
                "margin_outer_mm",
                "margin_top_mm",
                "margin_bottom_mm",
            ]),
            imposition: names(&["format"]),
            expected_state_version: None,
        }))
        .unwrap()
    {
        quire_core::command::CoreOutput::VolumeSettings(v) => *v,
        _ => unreachable!(),
    };

    let depth = srv.session.undo_depth();
    let args = json!({
        "typography": ["margin_inner_mm", "margin_outer_mm", "margin_top_mm", "margin_bottom_mm"],
        "imposition": ["format"],
    });
    let reset = srv
        .dispatch_tool("reset_settings", &args, Some(&http_ctx))
        .expect("reset the margins and the fold");
    assert_eq!(srv.session.undo_depth(), depth + 1, "one undo step");
    assert_eq!(reset["imposition"], json!(expected.imposition));
    assert_eq!(reset["layout"], json!(expected.layout));
    assert_eq!(reset["imposition"]["format"], "folio");
    assert_eq!(
        reset["imposition"]["sheet_margin_mm"], 8.0,
        "unnamed settings stay"
    );
    assert_eq!(
        reset["non_default"],
        json!({ "typography": [], "imposition": ["sheet_width_mm", "sheet_height_mm", "sheet_margin_mm"] })
    );

    let again = srv
        .dispatch_tool("reset_settings", &args, Some(&http_ctx))
        .expect("a second reset");
    assert_eq!(
        again["state_version"], reset["state_version"],
        "nothing to reset"
    );
    assert_eq!(srv.session.undo_depth(), depth + 1);

    let refused = srv
        .dispatch_tool(
            "reset_settings",
            &json!({ "typography": ["margin_inner_mm"] }),
            Some(&http_ctx),
        )
        .expect_err("one margin alone");
    assert_eq!(refused.structured.code, "invalid_input");
    assert!(refused.structured.message.contains("reset together"));

    let undone = srv
        .dispatch_tool("undo", &json!({}), Some(&http_ctx))
        .expect("undo");
    assert_eq!(undone["reverted_action"], "reset_settings");
    assert_eq!(srv.session.undo_depth(), depth);

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}
