mod common;

use std::io::Cursor;

use quire_core::archive::{export_project_archive, import_project_archive};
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

    // Multi-word quoted user identifiers (e.g. missing asset error) must be 100% redacted too.
    let _ = session.configure_image(
        AssetId("ZQXJ-SECRET-7781 two words".into()),
        Default::default(),
    );

    let bundle = session.export_trace_report();
    assert!(bundle.traces.len() >= 4);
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
            .work
            .assets
            .get(&AssetId("images/a.png".into()))
            .unwrap()
            .bytes,
        b"IMG_SLASH"
    );
    assert_eq!(
        restored
            .work
            .assets
            .get(&AssetId("images_a.png".into()))
            .unwrap()
            .bytes,
        b"IMG_UNDER"
    );

    // Missing asset blob in manifest must return Err, never silently zero-fill.
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        zw.start_file("project.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        let manifest = serde_json::to_vec(&project).unwrap();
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
