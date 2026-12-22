use std::fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::files::FileStore;
use crate::host::HostServices;
use crate::mcp::{HttpContext, McpServer};

use super::{encode_base64, temp_mcp_host};

#[test]
fn opening_a_book_reports_the_version_after_replaying_library_art() {
    let (tmp, host) = temp_mcp_host("opening-art");
    let mut server = McpServer::with_host(host, false);
    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>R</text></svg>"#;
    let asset = json!({
        "category": "ornaments", "asset_id": "rose", "filename": "rose.svg",
        "base64_data": encode_base64(svg),
    });
    server
        .dispatch_tool("register_local_asset", &asset, None)
        .unwrap();
    let book = json!({ "filename": "book.md", "base64_data": encode_base64(b"# First\n\nText.") });
    let archive = tmp.join("book.quire");
    for (tool, args) in [
        ("import_source", book.clone()),
        ("import_manuscripts", json!({ "files": [book] })),
        ("load_project_archive", json!({ "path": archive })),
        ("open_from_bookshelf", json!({ "project_id": "book" })),
    ] {
        let report = server.dispatch_tool(tool, &args, None).unwrap();
        assert!(server.library_craft_ids.contains("rose"));
        assert_eq!(
            report["state_version"],
            server.session.state_version(),
            "{tool}"
        );
        if tool == "import_source" {
            server
                .dispatch_tool(
                    "save_project_archive",
                    &json!({ "output_path": archive }),
                    None,
                )
                .unwrap();
            server
                .dispatch_tool("save_to_bookshelf", &json!({ "project_id": "book" }), None)
                .unwrap();
        }
    }
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn mcp_bookshelf_open_remembers_project_id_and_woodcut_keys_normalize() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    let tmp = std::env::temp_dir().join(format!("quire-mcp-bookshelf-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let host = Arc::new(HostServices::with_data_root(tmp.clone()));

    let work = Work {
        metadata: WorkMetadata {
            title: "Different Book Title".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Alpha paragraph text.".into(),
            )])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();

    let mut s1 = McpServer::with_host(Arc::clone(&host), false);
    s1.session.load_project_archive(&archive).unwrap();

    // Save under custom project_id "custom-slug-42".
    let saved = s1
        .dispatch_tool(
            "save_to_bookshelf",
            &json!({ "project_id": "custom-slug-42" }),
            None,
        )
        .unwrap();
    assert_eq!(saved["project_id"], "custom-slug-42");

    // Fresh session opens "custom-slug-42", edits a block, and saves WITHOUT project_id
    // -> must update "custom-slug-42" (creating a checkpoint), NOT a new "different-book-title"!
    let mut s2 = McpServer::with_host(Arc::clone(&host), false);
    s2.dispatch_tool(
        "open_from_bookshelf",
        &json!({ "project_id": "custom-slug-42" }),
        None,
    )
    .unwrap();
    s2.session
        .edit_block(NodeId(1), 0, "Updated craft text.".into())
        .unwrap();
    let resaved = s2
        .dispatch_tool("save_to_bookshelf", &json!({}), None)
        .unwrap();
    assert_eq!(resaved["project_id"], "custom-slug-42");
    assert_eq!(resaved["checkpoints"].as_array().unwrap().len(), 1);

    let listed = s2
        .dispatch_tool("list_bookshelf", &json!({}), None)
        .unwrap();
    assert_eq!(listed["projects"].as_array().unwrap().len(), 1);

    // Lowercase woodcut drop-cap keys ('a') normalize automatically to uppercase ('A').
    let svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>A</text></svg>"#;
    s2.session
        .add_custom_asset("init-a", "image/svg+xml", svg.to_vec())
        .unwrap();
    let typo = s2
        .dispatch_tool(
            "set_typography",
            &json!({
                "volume_id": 1,
                "patch": {
                    "drop_cap": {
                        "mode": "woodcut_images",
                        "assets_by_letter": { "a": "init-a" },
                        "lines": 3
                    }
                }
            }),
            None,
        )
        .unwrap();
    assert_eq!(
        typo["layout"]["drop_cap"]["assets_by_letter"]["A"],
        "init-a"
    );
    assert!(
        typo["layout"]["drop_cap"]["assets_by_letter"]
            .get("a")
            .is_none()
    );

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_cross_session_asset_and_font_refresh_propagates_add_overwrite_and_remove() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
        WorkMetadata,
    };
    use quire_core::typeset::FontRegistry;

    let tmp = std::env::temp_dir().join(format!(
        "quire-mcp-cross-session-sync-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let host = Arc::new(HostServices::with_data_root_and_fonts(
        tmp.clone(),
        Arc::new(FontRegistry::new()),
    ));

    let mut work = Work {
        metadata: WorkMetadata {
            title: "Sibling Sync Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(std::mem::take(&mut work));
    let archive_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>E</text></svg>"#;
    project
        .custom_assets
        .insert("embedded-dragon", "image/svg+xml", archive_svg.to_vec());
    let archive = export_project_archive(&project).unwrap();

    let mut session_a = McpServer::with_host(Arc::clone(&host), false);
    let mut session_b = McpServer::with_host(Arc::clone(&host), false);
    session_a.session.load_project_archive(&archive).unwrap();
    session_b.session.load_project_archive(&archive).unwrap();
    let mut illustrated = McpServer::with_host(Arc::clone(&host), false);
    illustrated.session.load_project_archive(&archive).unwrap();

    // 1. Session A registers a font from disk -> Session B immediately sees it on its next call!
    let font_src = tmp.join("test-serif.ttf");
    fs::write(
        &font_src,
        include_bytes!("../../../../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .unwrap();
    let reg_font = session_a
        .dispatch_tool(
            "register_font",
            &json!({ "path": font_src.to_str().unwrap() }),
            None,
        )
        .expect("session A register_font");
    let font_file = reg_font["filenames"][0].as_str().unwrap().to_string();

    let b_list = session_b
        .dispatch_tool("list_local_assets", &json!({}), None)
        .expect("session B local_assets list");
    let b_fams: Vec<&str> = b_list["loaded_font_families"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        b_fams
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
        "session B should load font installed by session A: {b_fams:?}"
    );

    // 2. Session A registers and then overwrites a craft asset -> Session B sees both versions
    //    WITHOUT touching its archive-embedded `embedded-dragon` asset!
    let svg_v1 =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>1</text></svg>"#;
    let svg_v2 =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>2</text></svg>"#;
    let orn_path = tmp.join("fleuron.svg");
    fs::write(&orn_path, svg_v1).unwrap();
    session_a
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "fleuron",
                "path": orn_path.to_str().unwrap()
            }),
            None,
        )
        .expect("session A register_asset v1");

    illustrated
        .dispatch_tool(
            "set_typography",
            &json!({ "volume_id": 1, "patch": { "chapter_heading_ornament_asset": "fleuron" } }),
            None,
        )
        .unwrap();
    let listed = observed_revision(&mut illustrated);
    let before_overwrite = illustrated.session.state_version();
    let unused = session_b.library_updates.book_revision;
    session_b.sync_library();
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(svg_v1.as_slice())
    );
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("embedded-dragon".into()))
            .map(|(_, b)| b),
        Some(archive_svg.as_slice())
    );

    fs::write(&orn_path, svg_v2).unwrap();
    session_a
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "fleuron",
                "path": orn_path.to_str().unwrap(),
                "overwrite": true
            }),
            None,
        )
        .expect("session A overwrite craft asset");

    session_b.sync_library();
    assert_eq!(session_b.library_updates.book_revision, unused);
    illustrated.sync_library();
    let replaced = illustrated.session.state_version();
    assert!(replaced > before_overwrite);
    assert_eq!(illustrated.library_updates.book_revision, replaced);
    illustrated.sync_library();
    assert_eq!(illustrated.library_updates.revision, replaced);
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(svg_v2.as_slice())
    );

    assert_stale_asset(
        &mut illustrated,
        "remove_local_asset",
        json!({
            "category": "ornaments", "asset_id": "fleuron", "expected_library_revision": listed
        }),
    );
    assert_eq!(illustrated.session.state_version(), replaced);
    assert_eq!(
        illustrated
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(svg_v2.as_slice())
    );

    // 3. Removing both files drops the unreferenced library artwork. The
    // open book keeps the selected body face and its own embedded artwork.
    let body = session_b.session.archive_font_key();
    assert_eq!(body.len(), 1);
    session_a
        .dispatch_tool(
            "remove_local_asset",
            &json!({ "category": "fonts", "asset_id": font_file }),
            None,
        )
        .expect("session A remove font");
    session_a
        .dispatch_tool(
            "remove_local_asset",
            &json!({ "category": "ornaments", "asset_id": "fleuron" }),
            None,
        )
        .expect("session A remove fleuron");

    let b_after = session_b
        .dispatch_tool("list_local_assets", &json!({}), None)
        .expect("session B list after removal");
    assert_eq!(b_after["library"]["fonts"], json!([]));
    assert_eq!(b_after["loaded_font_families"], json!(b_fams));
    assert_eq!(session_b.session.archive_font_key(), body);
    assert!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .is_none(),
        "session B should drop craft asset removed by session A"
    );
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("embedded-dragon".into()))
            .map(|(_, b)| b),
        Some(archive_svg.as_slice()),
        "archive-embedded custom assets must survive sibling library syncs"
    );

    let _ = fs::remove_dir_all(&tmp);
}

/// A library ornament printed only on divider pages counts as used by the open book: a new
/// drawing installed from another session reaches the divider and advances the book's version.
#[test]
fn a_sibling_overwrite_of_a_divider_ornament_reprints_the_open_books_dividers() {
    let (tmp, host) = temp_mcp_host("divider-library-art");
    let mut installer = McpServer::with_host(Arc::clone(&host), false);
    let mut binder = McpServer::with_host(host, false);
    let mut install = |ink: &str, overwrite: bool| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 30 10"><rect width="30" height="10" fill="{ink}"/></svg>"#
        );
        installer
            .dispatch_tool(
                "register_local_asset",
                &json!({
                    "category": "ornaments", "asset_id": "fleuron", "filename": "fleuron.svg",
                    "base64_data": encode_base64(svg.as_bytes()), "overwrite": overwrite,
                }),
                None,
            )
            .unwrap();
    };
    install("#111111", false);
    binder
        .dispatch_tool(
            "import_source",
            &json!({
                "filename": "book.md",
                "base64_data": encode_base64(b"# Part One\n\n## Chapter 1\n\nText."),
                "structure_policy": "h1_parts_h2_chapters",
            }),
            None,
        )
        .unwrap();
    binder
        .dispatch_tool(
            "set_typography",
            &json!({ "volume_id": 1, "patch": { "divider_ornament": { "asset": "fleuron" } } }),
            None,
        )
        .unwrap();
    let divider = |srv: &mut McpServer| {
        let structure = srv
            .dispatch_tool("inspect_structure", &json!({}), None)
            .unwrap();
        let preview = srv
            .dispatch_tool(
                "preview_chapter",
                &json!({
                    "volume_id": 1, "page_kind": "divider_page",
                    "node_id": structure["tree"][0]["id"],
                }),
                None,
            )
            .unwrap();
        preview["svgs"][0].as_str().unwrap().to_owned()
    };
    let (printed, version) = (divider(&mut binder), binder.session.state_version());
    assert_eq!(printed.matches("<image ").count(), 1);

    install("#222222", true);
    binder.sync_library();
    assert!(binder.session.state_version() > version);
    let reprinted = divider(&mut binder);
    assert_eq!(reprinted.matches("<image ").count(), 1);
    assert_ne!(reprinted, printed);

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_sibling_sync_preserves_same_id_archive_assets_and_embedded_fonts() {
    use quire_core::archive::export_project_archive;
    use quire_core::model::{
        AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
        WorkMetadata,
    };
    use quire_core::typeset::FontRegistry;

    let tmp = std::env::temp_dir().join(format!(
        "quire-mcp-archive-isolation-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();

    let host = Arc::new(HostServices::with_data_root_and_fonts(
        tmp.clone(),
        Arc::new(FontRegistry::new()),
    ));

    let book_svg =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>BOOK</text></svg>"#;
    let lib_svg_1 =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>LIB1</text></svg>"#;
    let lib_svg_2 =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><text>LIB2</text></svg>"#;
    let serif_bytes =
        include_bytes!("../../../../../web/public/fonts/LiberationSerif-Regular.ttf").to_vec();

    // Build a self-contained `.quire` archive embedding BOTH `fleuron` (ornament) and
    // `LiberationSerif-Regular.ttf` (referenced font family).
    let work = Work {
        metadata: WorkMetadata {
            title: "Self Contained Archive".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut project = Project::from_work(work);
    project.volumes[0].layout.font_family = "Liberation Serif".into();
    project.volumes[0].layout.scene_break_asset = Some(AssetId("fleuron".into()));
    project
        .custom_assets
        .insert("fleuron", "image/svg+xml", book_svg.to_vec());
    project
        .custom_fonts
        .insert("book-serif.ttf", "font/ttf", serif_bytes.clone());
    let archive_path = tmp.join("book.quire");
    fs::write(&archive_path, export_project_archive(&project).unwrap()).unwrap();

    let mut session_a = McpServer::with_host(Arc::clone(&host), false);
    let mut session_b = McpServer::with_host(Arc::clone(&host), false);

    // Pre-install BOTH the same font AND a same-ID `fleuron` into the library BEFORE B opens
    // the archive (tests both pre-existing collision on load and post-load sibling mutations).
    let font_src = tmp.join("lib-serif.ttf");
    fs::write(&font_src, &serif_bytes).unwrap();
    let reg_font = session_a
        .dispatch_tool(
            "register_font",
            &json!({ "path": font_src.to_str().unwrap() }),
            None,
        )
        .expect("register library font");
    let font_file = reg_font["filenames"][0].as_str().unwrap().to_string();

    let orn_path = tmp.join("fleuron.svg");
    fs::write(&orn_path, lib_svg_1).unwrap();
    session_a
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "fleuron",
                "path": orn_path.to_str().unwrap()
            }),
            None,
        )
        .unwrap();

    // Session B loads the self-contained archive via `project_archive`.
    session_b
        .dispatch_tool(
            "load_project_archive",
            &json!({ "path": archive_path.to_str().unwrap() }),
            None,
        )
        .expect("session B load archive");
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "loading archive must keep embedded fleuron over pre-existing library fleuron"
    );

    // Session A overwrites, removes, and re-registers a SAME-ID library asset `fleuron`.
    // Session B's archive-embedded `fleuron` must remain untouched at every step!
    fs::write(&orn_path, lib_svg_2).unwrap();
    session_a
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "fleuron",
                "path": orn_path.to_str().unwrap(),
                "overwrite": true
            }),
            None,
        )
        .unwrap();
    session_b.sync_library();
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "sibling overwrite must not clobber same-ID archive asset"
    );

    session_a
        .dispatch_tool(
            "remove_local_asset",
            &json!({ "category": "ornaments", "asset_id": "fleuron" }),
            None,
        )
        .unwrap();
    session_b.sync_library();
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "sibling remove must not delete same-ID archive asset"
    );

    fs::write(&orn_path, lib_svg_1).unwrap();
    session_a
        .dispatch_tool(
            "register_local_asset",
            &json!({
                "category": "ornaments",
                "asset_id": "fleuron",
                "path": orn_path.to_str().unwrap()
            }),
            None,
        )
        .unwrap();
    session_b.sync_library();
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "sibling re-register must not clobber same-ID archive asset"
    );
    session_a
        .dispatch_tool(
            "remove_local_asset",
            &json!({ "category": "ornaments", "asset_id": "fleuron" }),
            None,
        )
        .unwrap();
    session_b.sync_library();
    assert_eq!(
        session_b
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "second sibling remove must not delete same-ID archive asset"
    );

    // Session A removes the shared font from the library. Session B MUST keep
    // `"Liberation Serif"` from its own archive AND re-export it inside `.quire`!
    session_a
        .dispatch_tool(
            "remove_local_asset",
            &json!({ "category": "fonts", "asset_id": font_file }),
            None,
        )
        .unwrap();
    let b_list = session_b
        .dispatch_tool("list_local_assets", &json!({}), None)
        .unwrap();
    let b_fams: Vec<&str> = b_list["loaded_font_families"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        b_fams
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
        "archive-embedded font must survive sibling library removal: {b_fams:?}"
    );

    let reexport_path = tmp.join("reexported.quire");
    let saved_res = session_b
        .dispatch_tool(
            "save_project_archive",
            &json!({ "output_path": reexport_path.to_str().unwrap() }),
            None,
        )
        .expect("re-export archive from session B");
    assert_eq!(saved_res["output_path"], reexport_path.to_str().unwrap());
    let mut session_c = McpServer::with_host(Arc::clone(&host), false);
    session_c
        .dispatch_tool(
            "load_project_archive",
            &json!({ "path": reexport_path.to_str().unwrap() }),
            None,
        )
        .expect("load re-exported archive in fresh session C");
    assert!(
        session_c
            .session
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
        "re-exported archive must still embed its font"
    );
    assert_eq!(
        session_c
            .session
            .get_asset(&AssetId("fleuron".into()))
            .map(|(_, b)| b),
        Some(book_svg.as_slice()),
        "re-exported archive must still embed its ornament"
    );

    // Cross-session font overwrite: replacing a library font file propagates cleanly.
    let mono_bytes = [
        "/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
    ]
    .iter()
    .find_map(|p| fs::read(p).ok());
    if let Some(mono) = mono_bytes {
        let overwrite_src = tmp.join("slot.ttf");
        fs::write(&overwrite_src, &serif_bytes).unwrap();
        let mut session_d = McpServer::with_host(Arc::clone(&host), false);
        session_a
            .dispatch_tool(
                "register_font",
                &json!({ "path": overwrite_src.to_str().unwrap() }),
                None,
            )
            .unwrap();
        session_d.sync_library();
        assert!(
            session_d
                .session
                .font_families()
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif"))
        );

        fs::write(&overwrite_src, &mono).unwrap();
        session_a
            .dispatch_tool(
                "register_font",
                &json!({
                    "path": overwrite_src.to_str().unwrap(),
                    "overwrite": true
                }),
                None,
            )
            .unwrap();
        session_d.sync_library();
        let d_fams = session_d.session.font_families();
        assert!(
            !d_fams
                .iter()
                .any(|f| f.eq_ignore_ascii_case("Liberation Serif")),
            "overwritten library font must drop old family in sibling session: {d_fams:?}"
        );
        assert!(
            !d_fams.is_empty(),
            "overwritten library font must register new family in sibling session"
        );
    }

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn font_changes_preserve_savable_books_and_retry_when_the_book_shrinks() {
    use crate::assets::system_fonts::BUNDLED_LIBERATION_SERIF;
    use quire_core::archive::{MAX_ARCHIVE_ENTRY_BYTES, export_project_archive};
    use quire_core::error::ErrorReason;

    let (tmp, host) = temp_mcp_host("font-reload");
    let mut reader = McpServer::with_host(Arc::clone(&host), false);
    let mut installer = McpServer::with_host(Arc::clone(&host), false);
    reader
        .dispatch_tool(
            "import_source",
            &json!({
                "filename": "book.md", "base64_data": encode_base64(b"# First\n\nWords.")
            }),
            None,
        )
        .unwrap();
    let mut book = reader.session.project().unwrap().clone();
    book.volumes[0].title = "A".repeat(160);
    book.work_mut().unwrap().metadata.identifier = Some(String::new());
    let bytes = export_project_archive(&book).unwrap();
    let mut baseline = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let room = MAX_ARCHIVE_ENTRY_BYTES - baseline.by_name("project.json").unwrap().size() as usize;
    book.work_mut().unwrap().metadata.identifier = Some("x".repeat(room));
    let archive = export_project_archive(&book).unwrap();
    drop(book);
    reader.session.load_project_archive(&archive).unwrap();

    let before = reader.session.state_version();
    let upload = json!({
        "filename": "Paper.ttf", "base64_data": encode_base64(BUNDLED_LIBERATION_SERIF[0])
    });
    let err = reader
        .dispatch_tool("register_font", &upload, None)
        .unwrap_err();
    assert_eq!(err.structured.reason, Some(ErrorReason::ArchiveSizeLimit));
    assert!(host.assets().list().fonts.is_empty());
    installer
        .dispatch_tool("register_font", &upload, None)
        .unwrap();
    let mut spare = upload.clone();
    spare["filename"] = json!("Spare.ttf");
    installer
        .dispatch_tool("register_font", &spare, None)
        .unwrap();
    for _ in 0..2 {
        reader.sync_library();
        assert_eq!(reader.session.state_version(), before);
        assert!(reader.session.archive_font_key().is_empty());
    }
    // A removal or overwrite reloads every on-disk font, including Paper.ttf.
    // The reader has not accepted that revision yet.
    let rev = host.assets().font_revision();
    spare["overwrite"] = json!(true);
    for (tool, args) in [
        (
            "remove_local_asset",
            json!({"category": "fonts", "asset_id": "Spare.ttf"}),
        ),
        (
            "remove_fonts",
            json!({"filenames": ["Spare.ttf"], "expected_library_revision":observed_revision(&mut reader)}),
        ),
        ("register_font", spare),
    ] {
        let err = reader.dispatch_tool(tool, &args, None).unwrap_err();
        assert_eq!(err.structured.reason, Some(ErrorReason::ArchiveSizeLimit));
        assert_eq!(reader.session.state_version(), before);
        assert_eq!(host.assets().font_revision(), rev);
        assert_eq!(host.assets().list().fonts, ["Paper.ttf", "Spare.ttf"]);
    }
    reader.session.export_project_archive().unwrap();
    reader
        .dispatch_tool(
            "set_typography",
            &json!({"patch": {"title": "Short"}}),
            None,
        )
        .unwrap();
    reader.sync_library();
    assert_eq!(reader.session.archive_font_key().len(), 1);
    assert_eq!(
        reader.library_updates.book_revision,
        reader.session.state_version()
    );
    reader.session.export_project_archive().unwrap();
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn mcp_local_assets_register_font_accepts_zip_in_stdio_and_http_modes() {
    let (tmp, host) = temp_mcp_host("font-zip");
    let mut session_a = McpServer::with_host(Arc::clone(&host), false);
    let mut session_b = McpServer::with_host(Arc::clone(&host), false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test".into(),
        files: Arc::clone(&files),
        skip_file_output: false,
    };

    let regular = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .expect("bundled regular font");
    let bold = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Bold.ttf"),
    )
    .expect("bundled bold font");
    let italic = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Italic.ttf"),
    )
    .expect("bundled italic font");

    let zip_bytes = crate::assets::tests::build_stored_zip(&[
        ("OFL.txt", b"License text"),
        ("__MACOSX/static/._Demo-Regular.ttf", &regular),
        ("Demo-VariableFont_wght.ttf", &regular),
        ("static/Demo-Regular.ttf", &regular),
        ("static/Demo-Bold.ttf", &bold),
    ]);

    // 1. Stdio mode via host `path`.
    fs::create_dir_all(&tmp).unwrap();
    let disk_zip = tmp.join("Demo.zip");
    fs::write(&disk_zip, &zip_bytes).unwrap();
    let stdio_res = session_a
        .dispatch_tool(
            "register_font",
            &json!({
                "path": disk_zip.to_string_lossy()
            }),
            None,
        )
        .expect("stdio register_font zip");
    assert_eq!(stdio_res["saved_paths"].as_array().map(Vec::len), Some(2));
    assert_eq!(
        stdio_res["filenames"],
        json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
    );
    assert_eq!(stdio_res["faces_added"], 2);
    assert_eq!(stdio_res["skipped_variable_count"], 1);
    assert!(stdio_res["loaded_font_families"].is_array());

    // Sibling session syncs the newly registered fonts from disk.
    let b_list = session_b
        .dispatch_tool("list_local_assets", &json!({}), None)
        .unwrap();
    assert_eq!(
        b_list["library"]["fonts"],
        json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
    );

    // 2. HTTP mode via `upload_id` (conflict without overwrite, then success with overwrite).
    let (upload_id, _) = files
        .put(
            &http_ctx.session_id,
            "Demo.zip",
            "application/zip",
            &zip_bytes,
        )
        .unwrap();
    let conflict_err = session_a
        .dispatch_tool(
            "register_font",
            &json!({
                "upload_id": upload_id
            }),
            Some(&http_ctx),
        )
        .expect_err("duplicate zip upload without overwrite must fail");
    assert!(conflict_err.contains("already exist"));

    let http_overwrite = session_a
        .dispatch_tool(
            "register_font",
            &json!({
                "upload_id": upload_id,
                "overwrite": true
            }),
            Some(&http_ctx),
        )
        .expect("HTTP register_font zip overwrite");
    assert!(http_overwrite.get("saved_paths").is_none());
    assert_eq!(
        http_overwrite["filenames"],
        json!(["Demo-Bold.ttf", "Demo-Regular.ttf"])
    );
    assert_eq!(http_overwrite["skipped_variable_count"], 1);

    // 3. HTTP mode via `base64_data` WITHOUT `.zip` filename (magic bytes sniffing!).
    let italic_zip = crate::assets::tests::build_stored_zip(&[("static/Demo-Italic.ttf", &italic)]);
    let b64_res = session_a
        .dispatch_tool(
            "register_font",
            &json!({
                "base64_data": encode_base64(&italic_zip)
            }),
            Some(&http_ctx),
        )
        .expect("HTTP register_font zip via base64 magic sniffing");
    assert!(b64_res.get("saved_paths").is_none());
    assert_eq!(b64_res["filenames"], json!(["Demo-Italic.ttf"]));
    assert_eq!(b64_res["faces_added"], 1);
    assert_eq!(b64_res["skipped_variable_count"], 0);

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_local_assets_list_reports_parsed_font_families_in_stdio_and_http_without_host_paths() {
    let (tmp, host) = temp_mcp_host("font-families-list");
    let mut server = McpServer::with_host(Arc::clone(&host), false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quire-test-font-families".into(),
        files: Arc::clone(&files),
        skip_file_output: false,
    };

    let regular = std::fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .expect("bundled regular font");

    server
        .dispatch_tool(
            "register_font",
            &json!({
                "filename": "mystery-font.ttf",
                "base64_data": encode_base64(&regular)
            }),
            None,
        )
        .expect("register mystery-font.ttf");

    let stdio_list = server
        .dispatch_tool("list_local_assets", &json!({}), None)
        .expect("stdio local_assets list");
    assert_eq!(stdio_list["library"]["fonts"], json!(["mystery-font.ttf"]));
    assert_eq!(
        stdio_list["library"]["font_families"],
        json!({ "mystery-font.ttf": ["Liberation Serif"] })
    );

    let http_list = server
        .dispatch_tool("list_local_assets", &json!({}), Some(&http_ctx))
        .expect("http local_assets list");
    assert_eq!(http_list["library"]["fonts"], json!(["mystery-font.ttf"]));
    assert_eq!(
        http_list["library"]["font_families"],
        json!({ "mystery-font.ttf": ["Liberation Serif"] })
    );
    assert!(
        http_list["library"].get("root_dir").is_none(),
        "HTTP local_assets list must omit host root_dir: {http_list}"
    );
    let http_serialized = http_list.to_string();
    assert!(
        !http_serialized.contains(tmp.to_string_lossy().as_ref()),
        "HTTP local_assets list must not expose host paths: {http_serialized}"
    );

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn mcp_local_assets_exposes_quarantined_fonts_and_supports_reenable_and_remove() {
    let tmp =
        std::env::temp_dir().join(format!("quire-mcp-font-quarantine-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let regular = fs::read(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Regular.ttf"),
    )
    .expect("bundled regular font");
    let digest = quire_core::typeset::font_bytes_digest(&regular);

    // Pre-populate disk with an installed font and a leftover crash sentinel in font-quarantine.json.
    fs::create_dir_all(tmp.join("assets/fonts")).unwrap();
    fs::write(tmp.join("assets/fonts/Suspect.ttf"), &regular).unwrap();
    let sentinel = quire_core::typeset::FontQuarantineState {
        in_flight: vec![quire_core::typeset::ActiveFontRef {
            digest: digest.clone(),
            name: "Suspect.ttf".into(),
            is_system_font: false,
        }],
        ..Default::default()
    };
    fs::write(
        tmp.join("font-quarantine.json"),
        serde_json::to_vec_pretty(&sentinel).unwrap(),
    )
    .unwrap();

    let host = Arc::new(HostServices::with_data_root_and_fonts(
        tmp.clone(),
        Arc::new(quire_core::typeset::FontRegistry::new()),
    ));
    let mut server = McpServer::with_host(Arc::clone(&host), false);
    let files = Arc::new(FileStore::new().unwrap());
    let http_ctx = HttpContext {
        base_url: "http://127.0.0.1:7420".into(),
        session_id: "quarantine-test".into(),
        files: files.clone(),
        skip_file_output: false,
    };

    // Both stdio and HTTP list report the quarantined font and keep it unloaded from the session.
    for ctx in [None, Some(&http_ctx)] {
        let listed = server
            .dispatch_tool("list_local_assets", &json!({}), ctx)
            .expect("list quarantined fonts");
        assert_eq!(listed["library"]["fonts"], json!(["Suspect.ttf"]));
        assert_eq!(
            listed["library"]["quarantined_fonts"],
            json!([{ "digest": digest, "name": "Suspect.ttf", "is_system_font": false }])
        );
        assert_eq!(
            listed["library"]["font_digests"],
            json!({ "Suspect.ttf": digest })
        );
        assert_eq!(listed["loaded_font_families"], json!([]));
    }

    let before = observed_revision(&mut server);
    // Re-enabling via MCP action restores the font and clears quarantine.
    let reenabled = server
        .dispatch_tool(
            "reenable_font",
            &json!({ "asset_id": digest }),
            Some(&http_ctx),
        )
        .expect("reenable quarantined font");
    assert_eq!(reenabled["reenabled"], json!(true));
    assert_eq!(reenabled["quarantined_fonts"], json!([]));
    assert!(
        reenabled["loaded_font_families"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str() == Some("Liberation Serif"))
    );

    for id in [&digest, "Suspect.ttf"] {
        assert_stale_asset(
            &mut server,
            "remove_local_asset",
            json!({
                "category":"fonts", "asset_id":id, "expected_library_revision":before
            }),
        );
        assert_stale_asset(
            &mut server,
            "reenable_font",
            json!({
                "asset_id":id, "expected_library_revision":before
            }),
        );
    }
    assert!(tmp.join("assets/fonts/Suspect.ttf").exists());

    // Rejects unexpected fields on reenable_font.
    let bad = server
        .dispatch_tool(
            "reenable_font",
            &json!({ "asset_id": "Suspect.ttf", "category": "fonts" }),
            Some(&http_ctx),
        )
        .expect_err("category must be rejected on reenable_font");
    assert!(bad.contains("category"));

    files.cleanup();
    let _ = fs::remove_dir_all(&tmp);
}

fn observed_revision(server: &mut McpServer) -> String {
    server
        .dispatch_tool("list_local_assets", &json!({}), None)
        .unwrap()["library"]["library_revision"]
        .as_str()
        .unwrap()
        .to_string()
}

fn assert_stale_asset(server: &mut McpServer, name: &str, args: Value) {
    let result = server
        .handle_parsed_value(
            json!({
                "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": name, "arguments": args}
            }),
            None,
        )
        .unwrap();
    assert_eq!(
        result["result"]["_meta"]["quire_error"]["code"], "local_asset_library_changed",
        "{result}"
    );
}

#[test]
fn guarded_art_writes_compare_the_listed_name_even_after_session_sync() {
    for shared_host in [true, false] {
        guarded_art(shared_host);
    }
}

fn guarded_art(shared_host: bool) {
    let (tmp, host) = temp_mcp_host("guarded-art");
    let mut a = McpServer::with_host(Arc::clone(&host), false);
    let mut b = McpServer::with_host(
        if shared_host {
            Arc::clone(&host)
        } else {
            Arc::new(HostServices::with_data_root(tmp.clone()))
        },
        false,
    );
    let svg = |mark| {
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><text>{mark}</text></svg>"#
        )
    };
    for (category, id, alias) in [
        ("initials", "init-a", "INIT-A"),
        ("ornaments", "Rose", "rose"),
        ("pages", "Café", "cafe\u{301}"),
    ] {
        let upload = |name: &str, mark: char| {
            json!({
                "category":category, "asset_id":name, "filename":"art.svg",
                "overwrite":true, "base64_data":encode_base64(svg(mark).as_bytes())
            })
        };
        a.dispatch_tool("register_local_asset", &upload(id, 'a'), None)
            .unwrap();
        let old = observed_revision(&mut a);
        b.dispatch_tool("register_local_asset", &upload(alias, 'b'), None)
            .unwrap();
        a.sync_library();
        let fresh = observed_revision(&mut a);
        let version = a.session.state_version();
        for invalid in [Value::Null, json!(42), json!({})] {
            let err = a
                .dispatch_tool(
                    "remove_local_asset",
                    &json!({
                        "category":category, "asset_id":id, "expected_library_revision":invalid
                    }),
                    None,
                )
                .unwrap_err();
            assert_eq!(err.structured.code, "invalid_input");
        }
        let mut stale = upload(id, 'c');
        stale["expected_library_revision"] = json!(old);
        assert_stale_asset(&mut a, "register_local_asset", stale);
        for target in [id.to_owned(), format!("{alias}.svg")] {
            assert_stale_asset(
                &mut a,
                "remove_local_asset",
                json!({
                    "category":category, "asset_id":target, "expected_library_revision":old
                }),
            );
        }
        assert_eq!(
            host.assets()
                .read_craft_asset(Some(category), id)
                .unwrap()
                .1,
            svg('b').as_bytes()
        );
        assert_eq!(a.session.state_version(), version);
        assert_eq!(observed_revision(&mut a), fresh);
        let mut retry = upload(id, 'd');
        retry["expected_library_revision"] = json!(fresh);
        a.dispatch_tool("register_local_asset", &retry, None)
            .unwrap();
        let new = observed_revision(&mut a);
        b.dispatch_tool(
            "remove_local_asset",
            &json!({"category":category, "asset_id":id}),
            None,
        )
        .unwrap();
        retry["expected_library_revision"] = json!(new);
        assert_stale_asset(&mut a, "register_local_asset", retry);
        assert!(host.assets().read_craft_asset(Some(category), id).is_none());
    }
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn guarded_font_zip_checks_every_member_before_publishing_any_and_allows_disjoint_changes() {
    for shared_host in [true, false] {
        guarded_fonts(shared_host);
    }
}

fn guarded_fonts(shared_host: bool) {
    let (tmp, host) = temp_mcp_host("guarded-fonts");
    let mut a = McpServer::with_host(Arc::clone(&host), false);
    let mut b = McpServer::with_host(
        if shared_host {
            Arc::clone(&host)
        } else {
            Arc::new(HostServices::with_data_root(tmp.clone()))
        },
        false,
    );
    let regular = include_bytes!("../../../../../web/public/fonts/LiberationSerif-Regular.ttf");
    let bold = include_bytes!("../../../../../web/public/fonts/LiberationSerif-Bold.ttf");
    let path = tmp.join("assets/fonts");
    let old = observed_revision(&mut a);
    b.dispatch_tool(
        "register_font",
        &json!({
            "filename":"Face.ttf", "base64_data":encode_base64(bold)
        }),
        None,
    )
    .unwrap();
    let zip = crate::assets::tests::build_stored_zip(&[("A.ttf", regular), ("face.ttf", regular)]);
    let mut pack = json!({
        "filename":"faces.zip", "base64_data":encode_base64(&zip),
        "expected_library_revision":old, "overwrite":true
    });
    assert_stale_asset(&mut a, "register_font", pack.clone());
    assert_stale_asset(
        &mut a,
        "remove_local_asset",
        json!({
            "category":"fonts", "asset_id":"FACE.ttf", "expected_library_revision":old
        }),
    );
    assert!(!path.join("A.ttf").exists());
    assert_eq!(fs::read(path.join("Face.ttf")).unwrap(), bold.as_slice());
    pack["expected_library_revision"] = json!(observed_revision(&mut a));
    a.dispatch_tool("register_font", &pack, None).unwrap();
    let current = observed_revision(&mut a);
    for name in ["A.ttf", "face.ttf"] {
        let removed = a
            .dispatch_tool(
                "remove_local_asset",
                &json!({
                    "category":"fonts", "asset_id":name, "expected_library_revision":current
                }),
                None,
            )
            .unwrap();
        assert_eq!(removed["removed"], true);
    }
    assert_eq!(fs::read_dir(path).unwrap().count(), 0);
    let _ = fs::remove_dir_all(tmp);
}

#[test]
fn font_removal_checks_every_reviewed_file_and_book_version_before_committing_once() {
    let (tmp, host) = temp_mcp_host("remove-fonts");
    let mut owner = McpServer::with_host(Arc::clone(&host), false);
    let mut peer = McpServer::with_host(Arc::new(HostServices::with_data_root(tmp.clone())), false);
    let regular = include_bytes!("../../../../../web/public/fonts/LiberationSerif-Regular.ttf");
    let italic = include_bytes!("../../../../../web/public/fonts/LiberationSerif-Italic.ttf");
    let bold = include_bytes!("../../../../../web/public/fonts/LiberationSerif-Bold.ttf");
    let names = ["Book.ttf", "Italics.ttf"];
    let zip = crate::assets::tests::build_stored_zip(&[(names[0], regular), (names[1], italic)]);
    owner
        .dispatch_tool(
            "register_font",
            &json!({
                "filename":"faces.zip", "base64_data":encode_base64(&zip)
            }),
            None,
        )
        .unwrap();
    owner
        .dispatch_tool(
            "import_source",
            &json!({
                "filename":"book.md", "base64_data":encode_base64(b"# First\n\nWords")
            }),
            None,
        )
        .unwrap();
    let old = observed_revision(&mut owner);
    peer.dispatch_tool(
        "register_font",
        &json!({
            "filename":names[1], "base64_data":encode_base64(bold), "overwrite":true
        }),
        None,
    )
    .unwrap();
    let fresh = observed_revision(&mut owner);
    let version = owner.session.state_version();
    let key = owner.session.archive_font_key();
    let depth = (owner.session.undo_depth(), owner.session.redo_depth());
    let disk = host.assets().list().font_digests;
    let request = |targets: Value, revision: &str, expected: u64| json!({"filenames":targets, "expected_library_revision":revision, "expected_state_version":expected});
    for targets in [
        json!(names),
        json!([names[1], names[0]]),
        json!([names[0], "ITALICS.TTF"]),
    ] {
        assert_stale_asset(&mut owner, "remove_fonts", request(targets, &old, version));
    }
    for (input, code) in [
        (json!({"filenames":names}), "invalid_input"),
        (
            json!({"filenames":names, "expected_library_revision":null}),
            "invalid_input",
        ),
        (request(json!([]), &fresh, version), "invalid_input"),
        (
            request(json!([names[0], names[0]]), &fresh, version),
            "invalid_input",
        ),
        (
            request(json!([names[0], "../elsewhere.ttf"]), &fresh, version),
            "invalid_input",
        ),
        (
            request(json!([names[0], "Missing.ttf"]), &fresh, version),
            "asset_not_found",
        ),
        (request(json!(names), &fresh, version + 1), "stale_preview"),
    ] {
        let err = owner
            .dispatch_tool("remove_fonts", &input, None)
            .unwrap_err();
        assert_eq!(err.structured.code, code, "{input}");
    }
    assert_eq!(observed_revision(&mut owner), fresh);
    assert_eq!(host.assets().list().font_digests, disk);
    assert_eq!(owner.session.state_version(), version);
    assert_eq!(owner.session.archive_font_key(), key);
    assert_eq!(key.len(), 2);
    let args = request(json!(names), &fresh, version);
    let before = host.assets().font_revision();
    let result = owner.dispatch_tool("remove_fonts", &args, None).unwrap();
    assert_eq!(result["removed"], true);
    assert_eq!(result["project_changed"], false);
    assert_eq!(result["state_version"], owner.session.state_version());
    assert_eq!(host.assets().font_revision(), before + 1);
    assert!(host.assets().list().fonts.is_empty());
    assert_eq!(owner.session.archive_font_key(), key);
    assert_eq!(
        (owner.session.undo_depth(), owner.session.redo_depth()),
        depth
    );
    assert_stale_asset(&mut owner, "remove_fonts", args);
    let _ = fs::remove_dir_all(tmp);
}
