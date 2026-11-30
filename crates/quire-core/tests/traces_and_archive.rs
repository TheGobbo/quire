mod common;

use std::io::Cursor;

use quire_core::archive::{ArchiveError, export_project_archive, import_project_archive};
use quire_core::error::{ErrorCode, SessionError, format_error_chain};
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};
use quire_core::session::{QuireSession, TocPatch, TypographyPatch};
use quire_core::trace::{TraceBuffer, TraceLevel};

#[test]
fn trace_bundle_records_error_causes_enforces_cap_and_leaks_zero_private_data() {
    let secret_phrase = "CONFIDENTIAL_MANUSCRIPT_SENTENCE_99182";
    let secret_title = "PRIVATE_UNPUBLISHED_NOVEL_TITLE";
    let secret_author = "PEN_NAME_ZERO_LEAK";
    let secret_toc = "SECRET_CUSTOM_TOC_TITLE";

    let work = Work {
        metadata: WorkMetadata {
            title: secret_title.into(),
            authors: vec![secret_author.into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "CHAPTER_SECRET_HEADING".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text(secret_phrase.into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = QuireSession::new();
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    session.load_project_archive(&archive).unwrap();

    session
        .set_typography(
            1,
            TypographyPatch {
                toc: Some(TocPatch {
                    enabled: Some(true),
                    title: Some(secret_toc.into()),
                    style: None,
                    depth: None,
                }),
                ..Default::default()
            },
        )
        .unwrap();

    // Compile with no fonts loaded -> records SessionError::Typeset + cause TypesetError::NoFonts.
    let err = session
        .compile_and_inspect(1)
        .expect_err("compile without fonts must fail");
    assert!(err.to_string().contains("typesetting failed"));

    // Import error containing an archive path must be redacted in traces.
    struct FailingImporter;
    impl Importer for FailingImporter {
        fn format_id(&self) -> &'static str {
            "mock"
        }
        fn can_import(&self, _: &str, _: &[u8]) -> bool {
            true
        }
        fn import(&self, _: &[u8]) -> Result<Work, ImportError> {
            Err(ImportError::InvalidArchive(
                "OEBPS/secret_book_chapter_99.xhtml: corrupted stream".into(),
            ))
        }
    }
    let _ = session.import_source(&FailingImporter, b"bad");

    // Multi-word quoted user identifiers (e.g. missing asset error) and backtick-quoted serde keys must be 100% redacted too.
    let _ = session.configure_image(
        AssetId("ZQXJ-SECRET-7781 two words".into()),
        Default::default(),
    );
    let mut bad_field_zip = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut bad_field_zip);
        zw.start_file("project.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zw, br#"{"SECRET_ARCHIVE_FIELD_XYZ": 1}"#).unwrap();
        zw.finish().unwrap();
    }
    let _ = session.load_project_archive(&bad_field_zip.into_inner());

    let bundle = session.export_trace_report();
    assert!(bundle.traces.len() >= 5);
    let compile_ev = bundle
        .traces
        .iter()
        .find(|e| e.op == "compile_book")
        .unwrap();
    assert_eq!(compile_ev.level, TraceLevel::Error);
    assert_eq!(compile_ev.error.as_deref(), Some("typesetting failed"));
    assert_eq!(compile_ev.causes, vec!["no fonts loaded in font registry"]);
    assert!(compile_ev.duration_ms.is_some());

    let serialized = serde_json::to_string(&bundle).unwrap();
    assert!(!serialized.contains(secret_phrase));
    assert!(!serialized.contains(secret_title));
    assert!(!serialized.contains(secret_author));
    assert!(!serialized.contains(secret_toc));
    assert!(!serialized.contains("CHAPTER_SECRET_HEADING"));
    assert!(!serialized.contains("secret_book_chapter_99"));
    assert!(!serialized.contains("ZQXJ-SECRET-7781"));
    assert!(!serialized.contains("two words"));
    assert!(!serialized.contains("SECRET_ARCHIVE_FIELD_XYZ"));
    assert!(serialized.contains("<redacted-path>"));
    assert!(serialized.contains("<redacted>"));

    // Ring buffer eviction keeps latest N events and tracks dropped count accurately.
    let mut ring = TraceBuffer::new(3);
    for i in 0..5 {
        ring.record_ok("op", Some(1.0), format!("step {i}"));
    }
    let b = ring.build_bundle(0, None);
    assert_eq!(b.traces.len(), 3);
    assert_eq!(b.dropped_events, 2);
    assert_eq!(b.traces[0].seq, 3);
    assert_eq!(b.traces[2].seq, 5);
}

#[test]
fn archive_collision_free_keys_missing_asset_rejection_and_deterministic_pdf() {
    let mut assets = AssetStore::default();
    assets.insert("images/a.png", "image/png", b"IMG_SLASH".to_vec());
    assets.insert("images_a.png", "image/png", b"IMG_UNDER".to_vec());

    let work = Work {
        metadata: WorkMetadata {
            title: "Determinism & Archive".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text(
                "Deterministic craft typesetting produces identical bytes across runs. ".repeat(12),
            )])],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let project = Project::from_work(work);

    // Colliding asset keys ("images/a.png" vs "images_a.png") survive archive round-trip intact.
    let zip_bytes = export_project_archive(&project).expect("export must not collide");
    let restored = import_project_archive(&zip_bytes).expect("import must restore both assets");
    assert_eq!(
        restored
            .work()
            .unwrap()
            .assets
            .get(&AssetId("images/a.png".into()))
            .unwrap()
            .bytes,
        b"IMG_SLASH"
    );
    assert_eq!(
        restored
            .work()
            .unwrap()
            .assets
            .get(&AssetId("images_a.png".into()))
            .unwrap()
            .bytes,
        b"IMG_UNDER"
    );

    // Missing asset blob in manifest must return Err, never silently zero-fill.
    let manifest = {
        let mut zr = zip::ZipArchive::new(Cursor::new(&zip_bytes)).unwrap();
        let mut f = zr.by_name("project.json").unwrap();
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut f, &mut buf).unwrap();
        buf
    };
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        zw.start_file("project.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut zw, &manifest).unwrap();
        zw.finish().unwrap();
    }
    let err = import_project_archive(&cursor.into_inner()).expect_err("missing asset must fail");
    assert!(err.to_string().contains("missing asset"));

    // Two independent sessions loading the same archive produce byte-identical compiled + imposed PDFs.
    let Some(font_bytes) = common::load_test_font_bytes() else {
        return;
    };
    let mut s1 = QuireSession::new();
    s1.add_font_bytes(font_bytes.clone());
    s1.load_project_archive(&zip_bytes).unwrap();
    s1.compile_and_inspect(1).unwrap();
    let pdf1 = s1.compiled_pdf(1).unwrap().to_vec();
    let imp1 = s1.impose_volume(1).unwrap().pdf_bytes;

    let mut s2 = QuireSession::new();
    s2.add_font_bytes(font_bytes);
    s2.load_project_archive(&zip_bytes).unwrap();
    s2.compile_and_inspect(1).unwrap();
    let pdf2 = s2.compiled_pdf(1).unwrap().to_vec();
    let imp2 = s2.impose_volume(1).unwrap().pdf_bytes;

    assert_eq!(pdf1, pdf2, "compiled Typst PDF must be deterministic");
    assert_eq!(imp1, imp2, "imposed folio PDF must be deterministic");
}

#[test]
fn archive_embeds_only_referenced_user_fonts_and_assets_and_rejects_unsafe_paths_and_duplicate_ids()
{
    let Some(font_bytes) = common::load_test_font_bytes() else {
        return;
    };

    let work = Work {
        metadata: WorkMetadata {
            title: "Portable Craft Book".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::Paragraph(vec![Inline::Text("First paragraph of the book.".into())]),
                Block::SceneBreak,
                Block::Paragraph(vec![Inline::Text(
                    "Second paragraph after ornament.".into(),
                )]),
            ],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut s1 = QuireSession::new();
    // Register the test font as a USER font so we can test portable embedding.
    let added = s1.add_user_font_bytes("MyCustomBookSerif.ttf", font_bytes.clone());
    assert!(added > 0);
    let user_family = s1.font_families()[0].clone();

    let initial_archive = export_project_archive(&Project::from_work(work)).unwrap();
    s1.load_project_archive(&initial_archive).unwrap();

    // Add one REFERENCED custom ornament and one UNUSED custom ornament.
    let svg_used =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><path d="M0 5 H20"/></svg>"#;
    let svg_unused =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><circle cx="10" cy="5" r="4"/></svg>"#;
    s1.add_custom_asset("used-ornament", "image/svg+xml", svg_used.to_vec())
        .unwrap();
    s1.add_custom_asset("unused-ornament", "image/svg+xml", svg_unused.to_vec())
        .unwrap();
    s1.set_typography(
        1,
        TypographyPatch {
            font_family: Some(user_family.clone()),
            scene_break_asset: Some(Some(AssetId("used-ornament".into()))),
            ..Default::default()
        },
    )
    .unwrap();

    // Export portable `.quire` archive: must embed ONLY referenced user font + referenced ornament.
    let exported = s1.export_project_archive().unwrap();
    let inspected = import_project_archive(&exported).unwrap();
    assert!(
        inspected
            .custom_assets
            .get(&AssetId("used-ornament".into()))
            .is_some(),
        "referenced scene_break_asset must be embedded in archive"
    );
    assert!(
        inspected
            .custom_assets
            .get(&AssetId("unused-ornament".into()))
            .is_none(),
        "unused custom asset must NOT bloat exported archive"
    );
    assert!(
        inspected
            .custom_fonts
            .get(&AssetId("MyCustomBookSerif.ttf".into()))
            .is_some(),
        "referenced user font must be embedded in archive"
    );

    // Fresh session with ZERO pre-loaded fonts loads archive and compiles cleanly!
    let mut s_fresh = QuireSession::new();
    assert!(s_fresh.font_families().is_empty());
    s_fresh.load_project_archive(&exported).unwrap();
    assert!(
        s_fresh
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&user_family)),
        "embedded user font must be registered automatically on archive load"
    );
    let diag = s_fresh.compile_and_inspect(1).unwrap();
    assert!(
        !diag
            .warnings
            .iter()
            .any(|w| w.contains("not found in loaded fonts")),
        "fresh session must compile with zero missing-font warnings: {:?}",
        diag.warnings
    );

    // System/bundled fonts registered via `add_font_bytes` must NEVER be embedded in `.quire`.
    let mut s_sys = QuireSession::new();
    s_sys.add_font_bytes(font_bytes);
    s_sys.load_project_archive(&initial_archive).unwrap();
    let sys_exported = s_sys.export_project_archive().unwrap();
    let sys_inspected = import_project_archive(&sys_exported).unwrap();
    assert!(
        sys_inspected.custom_fonts.is_empty(),
        "system/bundled fonts must NOT be embedded in .quire archives"
    );

    // Duplicate NodeId in work tree must be rejected on archive load.
    let dup_work = Work {
        metadata: WorkMetadata {
            title: "Dup IDs".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "A".into(),
                blocks: vec![Block::Paragraph(vec![Inline::Text("One".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "B".into(),
                blocks: vec![Block::Paragraph(vec![Inline::Text("Two".into())])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let dup_zip = export_project_archive(&Project::from_work(dup_work)).unwrap();
    let mut s_dup = QuireSession::new();
    let dup_err = s_dup
        .load_project_archive(&dup_zip)
        .expect_err("duplicate NodeId in tree must be rejected");
    assert!(
        matches!(
            dup_err,
            SessionError::Archive(ArchiveError::InvalidProject(_))
        ),
        "expected Archive(InvalidProject), got: {dup_err:?}"
    );
    let dup_chain = format_error_chain(&dup_err);
    assert!(
        dup_chain.starts_with("project archive failed: invalid project data:")
            && dup_chain.contains("duplicate node_id 7"),
        "unexpected error: {dup_chain}"
    );

    // Path-traversal entry inside a `.quire` ZIP must be rejected upfront.
    let mut bad_zip = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut bad_zip);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("project.json", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"{}").unwrap();
        zw.start_file("../escape.txt", opts).unwrap();
        std::io::Write::write_all(&mut zw, b"evil").unwrap();
        zw.finish().unwrap();
    }
    let path_err = import_project_archive(&bad_zip.into_inner())
        .expect_err("path traversal ZIP entry must be rejected");
    assert!(
        path_err.to_string().contains("unsafe or disallowed"),
        "unexpected error: {path_err}"
    );
}

#[test]
fn archive_embedded_fonts_are_evicted_when_another_project_replaces_the_book() {
    let Some(font_bytes) = common::load_test_font_bytes() else {
        return;
    };
    let one_chapter_work = |title: &str| Work {
        metadata: WorkMetadata {
            title: title.into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text("Body text.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    struct WorkImporter(Work);
    impl Importer for WorkImporter {
        fn format_id(&self) -> &'static str {
            "mock"
        }
        fn can_import(&self, _: &str, _: &[u8]) -> bool {
            true
        }
        fn import(&self, _: &[u8]) -> Result<Work, ImportError> {
            Ok(self.0.clone())
        }
    }

    // Book A embeds a user font that its typography references.
    let mut author = QuireSession::new();
    author.add_user_font_bytes("BookAFace.ttf", font_bytes);
    let book_a_family = author.font_families()[0].clone();
    let book_a_plain = export_project_archive(&Project::from_work(one_chapter_work("A"))).unwrap();
    author.load_project_archive(&book_a_plain).unwrap();
    author
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some(book_a_family.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    let book_a = author.export_project_archive().unwrap();
    let book_b = export_project_archive(&Project::from_work(one_chapter_work("B"))).unwrap();
    let has_book_a_font = |s: &QuireSession| {
        s.font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case(&book_a_family))
    };

    let mut session = QuireSession::new();
    session.load_project_archive(&book_a).unwrap();
    assert!(has_book_a_font(&session), "Book A's embedded font loads");

    // Loading another archive evicts Book A's font, and Book B's export doesn't carry it.
    session.load_project_archive(&book_b).unwrap();
    assert!(
        !has_book_a_font(&session),
        "Book A's embedded font must not leak into Book B"
    );
    let book_b_export = session.export_project_archive().unwrap();
    assert!(
        import_project_archive(&book_b_export)
            .unwrap()
            .custom_fonts
            .is_empty()
    );

    // Importing a source file evicts it as well.
    session.load_project_archive(&book_a).unwrap();
    assert!(has_book_a_font(&session));
    session
        .import_source(&WorkImporter(one_chapter_work("C")), b"")
        .unwrap();
    assert!(!has_book_a_font(&session));

    // A font in the user's own library is not evicted on project change.
    let mut library_session = QuireSession::new();
    library_session.add_user_font_bytes("Library.ttf", common::load_test_font_bytes().unwrap());
    library_session.load_project_archive(&book_a).unwrap();
    library_session.load_project_archive(&book_b).unwrap();
    assert!(has_book_a_font(&library_session));
}

#[test]
fn archive_semantic_validation_errors_preserve_archive_framing_and_detail() {
    let dup_work = Work {
        metadata: WorkMetadata {
            title: "Duplicate Node Archive".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "First".into(),
                blocks: vec![Block::Paragraph(vec![Inline::Text("One.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "Second".into(),
                blocks: vec![Block::Paragraph(vec![Inline::Text("Two.".into())])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let dup_zip = export_project_archive(&Project::from_work(dup_work)).unwrap();
    let mut session = QuireSession::new();
    let dup_err = session
        .load_project_archive(&dup_zip)
        .expect_err("duplicate node_id archive must fail");
    assert!(
        matches!(
            dup_err,
            SessionError::Archive(ArchiveError::InvalidProject(_))
        ),
        "expected Archive(InvalidProject), got: {dup_err:?}"
    );
    assert_eq!(dup_err.code(), ErrorCode::ArchiveFailed);
    let dup_chain = format_error_chain(&dup_err);
    assert!(
        dup_chain.starts_with("project archive failed"),
        "expected archive framing: {dup_chain}"
    );
    assert!(
        dup_chain.contains("duplicate node_id 7"),
        "expected duplicate node_id detail: {dup_chain}"
    );

    let trim_work = Work {
        metadata: WorkMetadata {
            title: "Bad Trim Archive".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text("Body.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut bad_trim_project = Project::from_work(trim_work);
    bad_trim_project.volumes[0].layout.trim_width_mm = 10.0;
    let bad_trim_zip = export_project_archive(&bad_trim_project).unwrap();
    let trim_err = session
        .load_project_archive(&bad_trim_zip)
        .expect_err("invalid trim_width_mm archive must fail");
    assert!(
        matches!(
            trim_err,
            SessionError::Archive(ArchiveError::InvalidProject(_))
        ),
        "expected Archive(InvalidProject), got: {trim_err:?}"
    );
    assert_eq!(trim_err.code(), ErrorCode::ArchiveFailed);
    let trim_chain = format_error_chain(&trim_err);
    assert!(
        trim_chain.starts_with("project archive failed"),
        "expected archive framing: {trim_chain}"
    );
    assert!(
        trim_chain.contains("trim_width_mm must be between 50 and 500 mm"),
        "expected trim_width_mm detail: {trim_chain}"
    );
}
