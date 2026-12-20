use crate::common;

use std::io::Cursor;

use quire_core::archive::{ArchiveError, export_project_archive, import_project_archive};
use quire_core::error::{ErrorCode, SessionError, format_error_chain};
use quire_core::importer::{ImportError, Importer};
use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work, WorkMetadata,
};
use quire_core::session::{QuireSession, TocPatch, TypographyPatch};
use quire_core::structure::SplitPoint;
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
            blocks: vec![Block::paragraph(vec![Inline::Text(secret_phrase.into())])],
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
        fn import_with_context(
            &self,
            _: &[u8],
            _: &mut quire_core::importer::ImportContext<'_>,
        ) -> Result<Work, ImportError> {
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
            blocks: vec![Block::paragraph(vec![Inline::Text(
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
                Block::paragraph(vec![Inline::Text("First paragraph of the book.".into())]),
                Block::SceneBreak,
                Block::paragraph(vec![Inline::Text(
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
    s_sys.add_font_bytes(font_bytes.clone());
    s_sys.load_project_archive(&initial_archive).unwrap();
    let sys_exported = s_sys.export_project_archive().unwrap();
    let sys_inspected = import_project_archive(&sys_exported).unwrap();
    assert!(
        sys_inspected.custom_fonts.is_empty(),
        "system/bundled fonts must NOT be embedded in .quire archives"
    );

    // Chapter heading craft hooks (`chapter_heading_font` + `chapter_heading_ornament_*`) must
    // also embed their referenced user font (even when NOT used as body font) and ornament asset
    // in `.quire` archives and survive full reload into a fresh session.
    {
        use quire_core::model::ChapterHeadingOrnamentPosition;
        let mut s_ch = QuireSession::new();
        s_ch.add_user_font_bytes("HeadingDisplay.ttf", font_bytes.clone());
        let heading_family = user_family.clone();
        s_ch.load_project_archive(&initial_archive).unwrap();
        s_ch.add_custom_asset("heading-flourish", "image/svg+xml", svg_used.to_vec())
            .unwrap();
        s_ch.set_typography(
            1,
            TypographyPatch {
                font_family: Some("DifferentBodyFont".into()),
                chapter_heading_font: Some(Some(heading_family.clone())),
                chapter_heading_ornament_asset: Some(Some(AssetId("heading-flourish".into()))),
                chapter_heading_ornament_position: Some(ChapterHeadingOrnamentPosition::Above),
                chapter_heading_ornament_height_mm: Some(11.5),
                ..Default::default()
            },
        )
        .unwrap();
        let ch_archive = s_ch.export_project_archive().unwrap();
        let ch_inspected = import_project_archive(&ch_archive).unwrap();
        assert!(
            ch_inspected
                .custom_assets
                .get(&AssetId("heading-flourish".into()))
                .is_some(),
            "referenced chapter_heading_ornament_asset must be embedded in archive"
        );
        assert!(
            ch_inspected
                .custom_fonts
                .get(&AssetId("HeadingDisplay.ttf".into()))
                .is_some(),
            "referenced chapter_heading_font user font must be embedded in archive"
        );
        let mut s_reloaded = QuireSession::new();
        s_reloaded.load_project_archive(&ch_archive).unwrap();
        let reloaded_layout = s_reloaded.get_volume_settings(1).unwrap().layout;
        assert_eq!(
            reloaded_layout.chapter_heading_font.as_deref(),
            Some(heading_family.as_str())
        );
        assert_eq!(
            reloaded_layout.chapter_heading_ornament_asset,
            Some(AssetId("heading-flourish".into()))
        );
        assert_eq!(
            reloaded_layout.chapter_heading_ornament_position,
            ChapterHeadingOrnamentPosition::Above
        );
        assert_eq!(reloaded_layout.chapter_heading_ornament_height_mm, 11.5);
        let reloaded_diag = s_reloaded.compile_and_inspect(1).unwrap();
        assert!(
            !reloaded_diag.structured_warnings.iter().any(|w| matches!(
                w.detail,
                Some(quire_core::diagnostics::WarningDetail::ChapterHeadingFontFallback { .. })
            )),
            "reloaded archive must compile with zero chapter_heading_font fallback warnings: {:?}",
            reloaded_diag.warnings
        );
    }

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
                blocks: vec![Block::paragraph(vec![Inline::Text("One".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "B".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Two".into())])],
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
            blocks: vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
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
        fn import_with_context(
            &self,
            _: &[u8],
            _: &mut quire_core::importer::ImportContext<'_>,
        ) -> Result<Work, ImportError> {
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
                blocks: vec![Block::paragraph(vec![Inline::Text("One.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "Second".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Two.".into())])],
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
            blocks: vec![Block::paragraph(vec![Inline::Text("Body.".into())])],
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

/// Patches every ASCII and UTF-16BE occurrence of `"Liberation Serif"` inside a TrueType font's
/// `name` table to an equal-length family name (16 ASCII bytes), and optionally overrides
/// `OS/2.fsType` so tests can verify portable native system font embedding and license checks
/// identically across Linux, macOS, and Windows without relying on host OS fonts.
fn synthesize_test_system_font(
    base_ttf: &[u8],
    new_family_16_ascii: &str,
    os2_fs_type: Option<u16>,
) -> Vec<u8> {
    assert_eq!(new_family_16_ascii.len(), "Liberation Serif".len());
    let mut out = base_ttf.to_vec();
    let num_tables = u16::from_be_bytes([out[4], out[5]]) as usize;
    let old_ascii = b"Liberation Serif";
    let new_ascii = new_family_16_ascii.as_bytes();
    let old_utf16: Vec<u8> = "Liberation Serif"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let new_utf16: Vec<u8> = new_family_16_ascii
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();

    for i in 0..num_tables {
        let rec = 12 + i * 16;
        let tag = &out[rec..rec + 4];
        let offset =
            u32::from_be_bytes([out[rec + 8], out[rec + 9], out[rec + 10], out[rec + 11]]) as usize;
        let len = u32::from_be_bytes([out[rec + 12], out[rec + 13], out[rec + 14], out[rec + 15]])
            as usize;
        if tag == b"name" {
            let slice = &mut out[offset..offset + len];
            for pos in 0..=slice.len().saturating_sub(old_ascii.len()) {
                if &slice[pos..pos + old_ascii.len()] == old_ascii {
                    slice[pos..pos + old_ascii.len()].copy_from_slice(new_ascii);
                }
            }
            for pos in 0..=slice.len().saturating_sub(old_utf16.len()) {
                if &slice[pos..pos + old_utf16.len()] == old_utf16.as_slice() {
                    slice[pos..pos + old_utf16.len()].copy_from_slice(&new_utf16);
                }
            }
        } else if tag == b"OS/2"
            && let Some(fs_type) = os2_fs_type
            && len >= 10
        {
            out[offset + 8..offset + 10].copy_from_slice(&fs_type.to_be_bytes());
        }
    }
    out
}

fn portable_make_work() -> Work {
    Work {
        metadata: WorkMetadata {
            title: "Portable Font Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Portable typography across systems.".into(),
            )])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    }
}

/// Halves `head.unitsPerEm` (offset +18 inside `head`) so Typst doubles every glyph's layout size
/// and a different-metrics font produces a strictly higher page count.
fn halve_head_units_per_em(src: &[u8]) -> Vec<u8> {
    let mut out = src.to_vec();
    let num_tables = u16::from_be_bytes([out[4], out[5]]) as usize;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &out[rec..rec + 4] == b"head" {
            let off = u32::from_be_bytes([out[rec + 8], out[rec + 9], out[rec + 10], out[rec + 11]])
                as usize;
            let upem = u16::from_be_bytes([out[off + 18], out[off + 19]]);
            let halved = (upem / 2).max(64);
            out[off + 18..off + 20].copy_from_slice(&halved.to_be_bytes());
            break;
        }
    }
    out
}

fn add_fvar_table(src: &[u8], default_weight: u32) -> Vec<u8> {
    let mut copy = src.to_vec();
    let n_orig = u16::from_be_bytes([copy[4], copy[5]]) as usize;
    for i in 0..n_orig {
        let rec = 12 + i * 16;
        if &copy[rec..rec + 4] == b"OS/2" {
            let off = u32::from_be_bytes(copy[rec + 8..rec + 12].try_into().unwrap()) as usize;
            copy[off + 4..off + 6].copy_from_slice(&(default_weight as u16).to_be_bytes());
            break;
        }
    }
    let src = copy.as_slice();
    let num_tables = u16::from_be_bytes([src[4], src[5]]) as usize;
    let old_dir_end = 12 + num_tables * 16;
    let mut records: Vec<([u8; 4], u32, u32, u32)> = Vec::with_capacity(num_tables + 1);
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        records.push((
            src[rec..rec + 4].try_into().unwrap(),
            u32::from_be_bytes(src[rec + 4..rec + 8].try_into().unwrap()),
            u32::from_be_bytes(src[rec + 8..rec + 12].try_into().unwrap()) + 16,
            u32::from_be_bytes(src[rec + 12..rec + 16].try_into().unwrap()),
        ));
    }
    let mut fvar = Vec::with_capacity(36);
    fvar.extend_from_slice(&1u16.to_be_bytes());
    fvar.extend_from_slice(&0u16.to_be_bytes());
    fvar.extend_from_slice(&16u16.to_be_bytes());
    fvar.extend_from_slice(&2u16.to_be_bytes());
    fvar.extend_from_slice(&1u16.to_be_bytes());
    fvar.extend_from_slice(&20u16.to_be_bytes());
    fvar.extend_from_slice(&0u16.to_be_bytes());
    fvar.extend_from_slice(&4u16.to_be_bytes());
    fvar.extend_from_slice(b"wght");
    fvar.extend_from_slice(&(100u32 << 16).to_be_bytes());
    fvar.extend_from_slice(&(default_weight << 16).to_be_bytes());
    fvar.extend_from_slice(&(900u32 << 16).to_be_bytes());
    fvar.extend_from_slice(&0u16.to_be_bytes());
    fvar.extend_from_slice(&256u16.to_be_bytes());
    let new_num = (num_tables + 1) as u16;
    let mut out = Vec::with_capacity(src.len() + 16 + fvar.len() + 4);
    out.extend_from_slice(&src[..4]);
    out.extend_from_slice(&new_num.to_be_bytes());
    let entry_selector = (new_num as u32).ilog2() as u16;
    let search_range = (1u16 << entry_selector) * 16;
    let range_shift = new_num * 16 - search_range;
    out.extend_from_slice(&search_range.to_be_bytes());
    out.extend_from_slice(&entry_selector.to_be_bytes());
    out.extend_from_slice(&range_shift.to_be_bytes());
    let mut body_tail = src[old_dir_end..].to_vec();
    while !body_tail.len().is_multiple_of(4) {
        body_tail.push(0);
    }
    let fvar_offset = (12 + (new_num as usize) * 16 + body_tail.len()) as u32;
    records.push((*b"fvar", 0, fvar_offset, fvar.len() as u32));
    records.sort_by_key(|r| r.0);
    for (tag, checksum, offset, length) in records {
        out.extend_from_slice(&tag);
        out.extend_from_slice(&checksum.to_be_bytes());
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&length.to_be_bytes());
    }
    out.extend_from_slice(&body_tail);
    out.extend_from_slice(&fvar);
    out
}

fn build_two_face_ttc(face_a: &[u8], face_b: &[u8]) -> Vec<u8> {
    let header_len = 20u32;
    let off_a = header_len;
    let pad_a = (4 - (face_a.len() % 4)) % 4;
    let off_b = off_a + face_a.len() as u32 + pad_a as u32;
    let mut ttc = Vec::with_capacity(off_b as usize + face_b.len());
    ttc.extend_from_slice(b"ttcf");
    ttc.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    ttc.extend_from_slice(&2u32.to_be_bytes());
    ttc.extend_from_slice(&off_a.to_be_bytes());
    ttc.extend_from_slice(&off_b.to_be_bytes());

    let append_shifted = |dst: &mut Vec<u8>, font: &[u8], base_off: u32| {
        let start = dst.len();
        dst.extend_from_slice(font);
        let n = u16::from_be_bytes([font[4], font[5]]) as usize;
        for i in 0..n {
            let rec = start + 12 + i * 16;
            let old_off =
                u32::from_be_bytes([dst[rec + 8], dst[rec + 9], dst[rec + 10], dst[rec + 11]]);
            let shifted = old_off + base_off;
            dst[rec + 8..rec + 12].copy_from_slice(&shifted.to_be_bytes());
        }
    };
    append_shifted(&mut ttc, face_a, off_a);
    ttc.resize(ttc.len() + pad_a, 0);
    append_shifted(&mut ttc, face_b, off_b);
    ttc
}

struct PortableFontFixtures {
    base_ttf: Vec<u8>,
    bold_base: Vec<u8>,
    italic_base: Vec<u8>,
    permitted_ttf: Vec<u8>,
    restricted_ttf: Vec<u8>,
    user_override_ttf: Vec<u8>,
    system_bold_ttf: Vec<u8>,
    wide_metrics_ttf: Vec<u8>,
    wide_bold_ttf: Vec<u8>,
    wide_plus_bold_ttc: Vec<u8>,
    seed_archive: Vec<u8>,
    multi_seed: Vec<u8>,
    portable_quire: Vec<u8>,
    sender_pages: usize,
    wide_only_pages: usize,
    long_prose: String,
}

fn portable_font_fixtures() -> Option<&'static PortableFontFixtures> {
    use quire_core::session::TypographyPatch;
    use std::sync::OnceLock;

    static FIXTURES: OnceLock<Option<PortableFontFixtures>> = OnceLock::new();
    FIXTURES
        .get_or_init(|| {
            let base_ttf = common::load_test_font_bytes()?;
            let bold_base = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../web/public/fonts/LiberationSerif-Bold.ttf"),
            )
            .expect("bundled LiberationSerif-Bold.ttf");
            let italic_base = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../web/public/fonts/LiberationSerif-Italic.ttf"),
            )
            .expect("bundled LiberationSerif-Italic.ttf");

            let permitted_ttf =
                synthesize_test_system_font(&base_ttf, "PortSystem Serif", Some(0x0000));
            let restricted_ttf =
                synthesize_test_system_font(&base_ttf, "LockedFont Serif", Some(0x0002));
            let user_override_ttf =
                synthesize_test_system_font(&base_ttf, "PortSystem Serif", Some(0x0008));
            let system_bold_ttf =
                synthesize_test_system_font(&bold_base, "PortSystem Serif", Some(0x0000));
            let wide_metrics_ttf = halve_head_units_per_em(&permitted_ttf);
            let wide_bold_ttf = halve_head_units_per_em(&system_bold_ttf);
            let wide_plus_bold_ttc = build_two_face_ttc(&wide_metrics_ttf, &system_bold_ttf);

            let seed_archive =
                export_project_archive(&Project::from_work(portable_make_work())).unwrap();
            let long_prose = "Reproducible book pagination across operating systems relies on embedding exact font metrics inside portable archives. ".repeat(35);
            let mut multi_page_work = portable_make_work();
            multi_page_work.tree[0].blocks = (0..12)
                .map(|_| Block::paragraph(vec![Inline::Text(long_prose.clone())]))
                .collect();
            let multi_seed =
                export_project_archive(&Project::from_work(multi_page_work)).unwrap();

            let mut s_sender = QuireSession::new();
            s_sender.add_system_font_bytes("PortSystem-Regular.ttf", permitted_ttf.clone());
            s_sender.load_project_archive(&multi_seed).unwrap();
            s_sender
                .set_typography(
                    1,
                    TypographyPatch {
                        font_family: Some("PortSystem Serif".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let sender_pages = s_sender.compile_and_inspect(1).unwrap().total_pages;
            let portable_quire = s_sender
                .export_project_archive_with_report()
                .unwrap()
                .bytes;

            let mut s_wide_only = QuireSession::new();
            s_wide_only.add_system_font_bytes("PortSystem-Wide.ttf", wide_metrics_ttf.clone());
            s_wide_only.load_project_archive(&multi_seed).unwrap();
            s_wide_only
                .set_typography(
                    1,
                    TypographyPatch {
                        font_family: Some("PortSystem Serif".into()),
                        ..Default::default()
                    },
                )
                .unwrap();
            let wide_only_pages = s_wide_only.compile_and_inspect(1).unwrap().total_pages;

            Some(PortableFontFixtures {
                base_ttf,
                bold_base,
                italic_base,
                permitted_ttf,
                restricted_ttf,
                user_override_ttf,
                system_bold_ttf,
                wide_metrics_ttf,
                wide_bold_ttf,
                wide_plus_bold_ttc,
                seed_archive,
                multi_seed,
                portable_quire,
                sender_pages,
                wide_only_pages,
                long_prose,
            })
        })
        .as_ref()
}

pub(super) fn portable_fallback_font() -> Vec<u8> {
    // Only the bundled italic face covers U+F001. Give it a separate family so the
    // test exercises an automatic fallback without depending on host fonts.
    let italic = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../web/public/fonts/LiberationSerif-Italic.ttf"),
    )
    .expect("bundled italic");
    synthesize_test_system_font(&italic, "PortSystem Serif", Some(0))
}

#[track_caller]
fn assert_printed_fallback(recipient: &mut QuireSession, printed: bool) {
    use quire_core::diagnostics::{WarningCode, WarningDetail};

    let diag = recipient.compile_and_inspect(1).unwrap();
    let mut notes = Vec::new();
    for warning in &diag.structured_warnings {
        assert_ne!(warning.code, WarningCode::MissingGlyphs, "{warning:?}");
        if let Some(WarningDetail::FallbackFontUsed { family, sample }) = &warning.detail {
            notes.push((
                family.as_str(),
                sample.as_str(),
                warning.page,
                warning.is_informational(),
            ));
        }
    }
    let expected = printed.then_some((
        "PortSystem Serif",
        "\u{f001}",
        Some(diag.chapters[0].start_page),
        true,
    ));
    assert_eq!(notes, expected.as_slice());
}

#[test]
fn generated_glyphs_use_a_portable_font_only_when_printed() {
    use quire_core::model::ChapterLabelMode;

    let regular = common::load_test_font_bytes().expect("bundled regular");
    let mut author = QuireSession::new();
    author.add_font_bytes(regular.clone());
    author.add_user_font_bytes("Fallback.ttf", portable_fallback_font());
    let mut recipient = QuireSession::new();
    recipient.add_font_bytes(regular);
    let mut check = |project: Project, printed: bool| {
        author
            .load_project_archive(&export_project_archive(&project).unwrap())
            .unwrap();
        let refs = author.referenced_active_font_refs(Some(1), &[]);
        assert_eq!(refs.len(), usize::from(printed));
        let archive = author.export_project_archive().unwrap();
        recipient.load_project_archive(&archive).unwrap();
        assert_eq!(
            recipient
                .font_families()
                .iter()
                .any(|f| f == "PortSystem Serif"),
            printed
        );
        assert_printed_fallback(&mut recipient, printed);
    };

    for (mode, title, printed) in [
        (ChapterLabelMode::LabeledNumber, "The Storm", true),
        (ChapterLabelMode::LabeledRoman, "The Storm", true),
        (ChapterLabelMode::None, "The Storm", false),
        (ChapterLabelMode::Number, "The Storm", false),
        (ChapterLabelMode::Roman, "The Storm", false),
        (ChapterLabelMode::LabeledNumber, "1. The Storm", false),
        (ChapterLabelMode::LabeledRoman, "I. The Storm", false),
    ] {
        let mut work = portable_make_work();
        work.tree[0].title = title.into();
        let mut project = Project::from_work(work);
        let layout = &mut project.volumes[0].layout;
        layout.chapter_label_mode = mode;
        layout.chapter_label_text = Some("Music \u{f001}".into());
        check(project, printed);
    }

    for extra in [
        None,
        Some(Block::SceneBreak),
        Some(Block::BlockQuote(vec![Block::SceneBreak])),
    ] {
        let mut work = portable_make_work();
        let printed = extra.is_some();
        work.tree[0].blocks.extend(extra);
        let mut project = Project::from_work(work);
        project.volumes[0].layout.scene_break_glyph = "\u{f001}".into();
        check(project, printed);
    }

    for custom in [false, true] {
        for (bytes, printed) in [(common::make_png(8, 8), false), (vec![1], true)] {
            let mut work = portable_make_work();
            work.tree[0].blocks.push(Block::SceneBreak);
            let mut project = Project::from_work(work);
            let store = if custom {
                &mut project.custom_assets
            } else {
                &mut project.work_mut().unwrap().assets
            };
            let image = store.insert("ornament.png", "image/png", bytes);
            let layout = &mut project.volumes[0].layout;
            layout.scene_break_glyph = "\u{f001}".into();
            layout.scene_break_asset = Some(image);
            check(project, printed);
        }
    }
}

#[test]
fn library_removal_keeps_fallback_ink_in_current_and_restorable_text() {
    let regular = common::load_test_font_bytes().expect("bundled regular");
    let fallback = portable_fallback_font();
    let plain = export_project_archive(&Project::from_work(portable_make_work())).unwrap();
    let marked = "A musical mark \u{f001}.".to_owned();
    for (operation, whole_book) in [
        ("live", false),
        ("undo", false),
        ("redo", false),
        ("undo", true),
        ("redo", true),
    ] {
        let mut author = QuireSession::new();
        author.add_font_bytes(regular.clone());
        author.load_project_archive(&plain).unwrap();
        let change = |s: &mut QuireSession, previous: &str, value: &str| {
            if whole_book {
                s.replace_text(None, previous, value, true, false, false)
                    .unwrap();
            } else {
                s.edit_block(NodeId(1), 0, value.to_owned()).unwrap();
            }
        };
        change(&mut author, "Portable typography across systems.", &marked);
        let file = "Script.ttf";
        author.add_user_font_bytes(file, fallback.clone());
        assert_printed_fallback(&mut author, true);
        let printed = author.compiled_pdf(1).unwrap().to_vec();
        let expected = author.archive_font_key();
        assert_eq!(expected.len(), 1);
        match operation {
            "undo" => change(&mut author, &marked, "No symbols."),
            "redo" => {
                author.undo().unwrap();
            }
            _ => {}
        }
        let version = author.state_version();
        let depths = (author.undo_depth(), author.redo_depth());
        let key = author.archive_font_key();
        let plan = author
            .prepare_font_removal(&[file.into()], Some(version), None)
            .unwrap();
        assert_eq!(author.state_version(), version);
        author.apply_font_removal(plan);
        assert_eq!((author.undo_depth(), author.redo_depth()), depths);
        assert_eq!(author.archive_font_key(), key);
        if operation != "live" {
            assert!(key.is_empty());
            assert_printed_fallback(&mut author, false);
            if operation == "undo" {
                author.undo().unwrap();
            } else {
                author.redo().unwrap();
            }
        }
        assert_eq!(author.archive_font_key(), expected);
        assert_printed_fallback(&mut author, true);
        assert!(author.compiled_pdf(1).unwrap() == printed);
        let bytes = author.export_project_archive().unwrap();
        let mut reader = QuireSession::new();
        reader.add_font_bytes(regular.clone());
        reader.load_project_archive(&bytes).unwrap();
        assert_eq!(reader.archive_font_key(), expected);
        assert_printed_fallback(&mut reader, true);
        author.load_project_archive(&plain).unwrap();
        assert_eq!(author.font_families(), vec!["Liberation Serif"]);
    }
}

/// History can hold text that only lives in a chapter on the far side of a merge or a split,
/// so a font removal has to follow undo and redo across chapter boundaries.
#[test]
fn library_removal_keeps_fallback_ink_restorable_across_chapter_merges_and_splits() {
    use quire_core::diagnostics::{WarningCode, WarningDetail};

    // The mark may print in either chapter, so only its family and glyph are checked.
    let prints_mark = |s: &mut QuireSession| {
        let diag = s.compile_and_inspect(1).unwrap();
        let mut found = false;
        for warning in &diag.structured_warnings {
            assert_ne!(warning.code, WarningCode::MissingGlyphs, "{warning:?}");
            if let Some(WarningDetail::FallbackFontUsed { family, sample }) = &warning.detail {
                assert_eq!(
                    (family.as_str(), sample.as_str()),
                    ("PortSystem Serif", "\u{f001}")
                );
                found = true;
            }
        }
        found
    };
    let regular = common::load_test_font_bytes().expect("bundled regular");
    let fallback = portable_fallback_font();
    let marked = "A musical mark \u{f001}.";
    let para = |text: &str| Block::paragraph(vec![Inline::Text(text.into())]);
    let book = |chapters: Vec<Vec<Block>>| {
        let mut work = portable_make_work();
        work.tree = chapters
            .into_iter()
            .enumerate()
            .map(|(i, blocks)| LiteraryNode {
                id: NodeId(i as u32 + 1),
                kind: NodeKind::Chapter,
                title: format!("Chapter {}", i + 1),
                blocks,
                children: Vec::new(),
            })
            .collect();
        export_project_archive(&Project::from_work(work)).unwrap()
    };
    let two = book(vec![vec![para("First.")], vec![para("Second.")]]);
    let joined = |opening: &str| {
        book(vec![vec![
            para(opening),
            Block::heading(2, vec![Inline::Text("Chapter 2".into())]),
            para("Second."),
        ]])
    };
    for case in [
        "undo a merge",
        "undo a split",
        "redo a split",
        "redo a merge",
    ] {
        let mut author = QuireSession::new();
        author.add_font_bytes(regular.clone());
        let file = "Script.ttf";
        let add_font = |s: &mut QuireSession| {
            s.add_user_font_bytes(file, fallback.clone());
            assert!(prints_mark(s));
            s.archive_font_key()
        };
        let expected = match case {
            "undo a merge" => {
                author.load_project_archive(&two).unwrap();
                author.edit_block(NodeId(2), 0, marked.into()).unwrap();
                let key = add_font(&mut author);
                author
                    .edit_block(NodeId(2), 0, "No symbols.".into())
                    .unwrap();
                author.merge_literary_with_previous(NodeId(2)).unwrap();
                key
            }
            "undo a split" => {
                author.load_project_archive(&joined(marked)).unwrap();
                let key = add_font(&mut author);
                author
                    .edit_block(NodeId(1), 0, "No symbols.".into())
                    .unwrap();
                author
                    .split_literary_at(&[SplitPoint::title(NodeId(1), 1)], None)
                    .unwrap();
                key
            }
            "redo a split" => {
                author.load_project_archive(&joined("First.")).unwrap();
                let split = author
                    .split_literary_at(&[SplitPoint::title(NodeId(1), 1)], None)
                    .unwrap();
                let guest = split.created_node_ids[0];
                author.edit_block(guest, 0, marked.into()).unwrap();
                let key = add_font(&mut author);
                author.undo().unwrap();
                author.undo().unwrap();
                key
            }
            _ => {
                author.load_project_archive(&two).unwrap();
                author.edit_block(NodeId(2), 0, marked.into()).unwrap();
                let key = add_font(&mut author);
                author.merge_literary_with_previous(NodeId(2)).unwrap();
                author.undo().unwrap();
                author.undo().unwrap();
                key
            }
        };
        assert_eq!(expected.len(), 1, "{case}");
        assert!(!prints_mark(&mut author), "{case}");
        let depths = (author.undo_depth(), author.redo_depth());
        let plan = author
            .prepare_font_removal(&[file.into()], Some(author.state_version()), None)
            .unwrap();
        author.apply_font_removal(plan);
        assert_eq!((author.undo_depth(), author.redo_depth()), depths, "{case}");
        assert!(author.archive_font_key().is_empty(), "{case}");
        for _ in 0..2 {
            if case.starts_with("undo") {
                author.undo().unwrap();
            } else {
                author.redo().unwrap();
            }
        }
        assert_eq!(author.archive_font_key(), expected, "{case}");
        assert!(prints_mark(&mut author), "{case}");
    }
}

/// A chapter split off in history can later print on its own while its source stays
/// excluded, so font removal has to credit the new chapter with the joined text.
#[test]
fn library_removal_keeps_fallback_ink_of_a_split_chapter_included_after_its_excluded_source() {
    use quire_core::diagnostics::WarningDetail;

    let prints_mark = |s: &mut QuireSession| {
        let diag = s.compile_and_inspect(1).unwrap();
        diag.structured_warnings.iter().any(|w| {
            matches!(&w.detail, Some(WarningDetail::FallbackFontUsed { family, .. })
                if family == "PortSystem Serif")
        })
    };
    let para = |text: &str| Block::paragraph(vec![Inline::Text(text.into())]);
    let mut work = portable_make_work();
    work.tree = vec![
        LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                para("First."),
                Block::heading(2, vec![Inline::Text("Chapter 2".into())]),
                para("Second."),
            ],
            children: Vec::new(),
        },
        LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "Chapter 3".into(),
            blocks: vec![para("Third.")],
            children: Vec::new(),
        },
    ];
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    let mut author = QuireSession::new();
    author.add_font_bytes(common::load_test_font_bytes().expect("bundled regular"));
    author.load_project_archive(&archive).unwrap();
    // No state before the split prints the mark: it is written only once the
    // chapter is excluded.
    author
        .update_node(NodeId(1), None, None, Some(true))
        .unwrap();
    author
        .edit_block(NodeId(1), 2, "A musical mark \u{f001}.".into())
        .unwrap();
    let file = "Script.ttf";
    author.add_user_font_bytes(file, portable_fallback_font());
    let split = author
        .split_literary_at(&[SplitPoint::title(NodeId(1), 1)], None)
        .unwrap();
    let guest = split.created_node_ids[0];
    author.update_node(guest, None, None, Some(false)).unwrap();
    assert!(prints_mark(&mut author));
    let expected = author.archive_font_key();
    assert_eq!(expected.len(), 1);
    author.undo().unwrap();
    author.undo().unwrap();
    assert!(!prints_mark(&mut author));

    let plan = author
        .prepare_font_removal(&[file.into()], Some(author.state_version()), None)
        .unwrap();
    author.apply_font_removal(plan);
    assert!(author.archive_font_key().is_empty());
    author.redo().unwrap();
    author.redo().unwrap();
    assert_eq!(author.archive_font_key(), expected);
    assert!(prints_mark(&mut author));
}

#[test]
fn historical_fallbacks_follow_printed_captions_labels_and_scene_artwork() {
    use quire_core::model::{ChapterLabelMode, ImagePlacement, ImageSpecPatch};

    let regular = common::load_test_font_bytes().expect("bundled regular");
    for source in ["caption", "label", "ornament", "unused"] {
        let mut work = portable_make_work();
        let figure = work.assets.insert("figure.png", "image/png", vec![1]);
        work.tree[0].title = "First light".into();
        work.tree[0].blocks.push(Block::BlockQuote(vec![
            Block::Image {
                asset_id: figure.clone(),
                alt: String::new(),
                caption: Some("Plate".into()),
            },
            Block::SceneBreak,
        ]));
        let mut project = Project::from_work(work);
        let layout = &mut project.volumes[0].layout;
        if source == "ornament" {
            layout.scene_break_glyph = "\u{f001}".into();
            layout.scene_break_asset = Some(figure.clone());
        } else if source == "label" {
            layout.chapter_label_mode = ChapterLabelMode::LabeledNumber;
            layout.chapter_label_text = Some("Music \u{f001}".into());
        } else {
            let spec = project.image_overrides.entry(figure.clone()).or_default();
            spec.caption_override = Some("Music \u{f001}".into());
            if source == "unused" {
                spec.placement = ImagePlacement::Hidden;
            }
        }
        let mut s = QuireSession::new();
        s.add_font_bytes(regular.clone());
        s.add_user_font_bytes("Music.ttf", portable_fallback_font());
        s.load_project_archive(&export_project_archive(&project).unwrap())
            .unwrap();
        let selected = s.archive_font_key();
        assert_eq!(selected.is_empty(), source == "unused", "{source}");
        match source {
            "label" => s
                .update_node(NodeId(1), Some("1. First light".into()), None, None)
                .unwrap(),
            "ornament" => {
                s.replace_book_asset(&figure, "image/png", common::make_png(8, 8))
                    .unwrap();
            }
            _ => {
                s.configure_image(
                    figure,
                    ImageSpecPatch {
                        caption_override: Some(Some("Plate".into())),
                        ..Default::default()
                    },
                )
                .unwrap();
            }
        }
        s.set_typography(
            1,
            TypographyPatch {
                title: Some("Plain".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(s.archive_font_key().is_empty());
        let plan = s
            .prepare_font_removal(&["Music.ttf".into()], None, None)
            .unwrap();
        s.apply_font_removal(plan);
        assert_eq!(
            s.font_families().iter().any(|f| f == "PortSystem Serif"),
            source != "unused"
        );
        s.undo().unwrap();
        assert!(s.archive_font_key().is_empty());
        s.undo().unwrap();
        assert_eq!(s.archive_font_key(), selected, "{source}");
    }
}

#[test]
fn automatic_fallback_order_survives_a_move_between_library_and_archive() {
    let fixtures = portable_font_fixtures().expect("bundled faces");
    let mut work = portable_make_work();
    work.tree[0].blocks.push(Block::paragraph(vec![Inline::Text(
        "Music \u{f001}.".into(),
    )]));
    let source = export_project_archive(&Project::from_work(work)).unwrap();
    let chosen = portable_fallback_font();
    let other = synthesize_test_system_font(&fixtures.italic_base, "RiverStone Serif", Some(0));
    let collection = build_two_face_ttc(&other, &fixtures.restricted_ttf);
    for (first, second, competitor) in [
        ("alpha.ttf", "beta.ttf", &other),
        ("~sys-old.ttf", "Ä.ttf", &other),
        ("z.ttf", "a.ttc", &collection),
    ] {
        for remove in [first, second] {
            let mut s = QuireSession::new();
            s.add_font_bytes(fixtures.base_ttf.clone());
            // The nearest style lacks this glyph. Typst may need to break
            // the tie itself after exhausting the requested family stack.
            s.add_system_font_bytes("Other.ttf", fixtures.system_bold_ttf.clone());
            s.add_user_font_bytes(second, competitor.clone());
            s.add_user_font_bytes(first, chosen.clone());
            s.load_project_archive(&source).unwrap();
            let selected = s.archive_font_key();
            assert_eq!(selected.len(), 1);
            assert_printed_fallback(&mut s, true);
            let pdf = s.compiled_pdf(1).unwrap().to_vec();
            let plan = s
                .prepare_font_removal(&[remove.to_string()], None, None)
                .unwrap();
            s.apply_font_removal(plan);
            assert_eq!(s.archive_font_key(), selected);
            assert_eq!(
                s.font_families().iter().any(|f| f == "RiverStone Serif"),
                remove != second
            );
            assert_printed_fallback(&mut s, true);
            assert!(s.compiled_pdf(1).unwrap() == pdf);
            let book = s.export_project_archive().unwrap();
            s.load_project_archive(&book).unwrap();
            assert_eq!(s.archive_font_key(), selected);
            assert_printed_fallback(&mut s, true);
        }
    }
}

#[test]
fn automatic_fallback_survives_alias_removal_history_and_recipient_libraries() {
    let fixtures = portable_font_fixtures().expect("bundled faces");
    let plain = export_project_archive(&Project::from_work(portable_make_work())).unwrap();
    let chosen = portable_fallback_font();
    let other = synthesize_test_system_font(&fixtures.italic_base, "RiverStone Serif", Some(0));
    let collection = build_two_face_ttc(&chosen, &fixtures.restricted_ttf);
    let rival = build_two_face_ttc(&other, &fixtures.restricted_ttf);
    for (first, middle, last, selected, competitor, state) in [
        ("A.ttf", "B.ttf", "C.ttf", &chosen, &other, "live"),
        ("~sys-X.ttf", "~sys-Y.ttf", "Ä.ttf", &chosen, &other, "undo"),
        ("A.ttc", "B.ttc", "Z.ttc", &collection, &rival, "redo"),
    ] {
        let files = [(last, selected), (middle, competitor), (first, selected)];
        let library = |indices: &[usize]| {
            let mut session = QuireSession::new();
            session.add_font_bytes(fixtures.base_ttf.clone());
            for &i in indices {
                let (name, bytes) = files[i];
                assert!(session.add_user_font_bytes(name, bytes.clone()) > 0);
            }
            session
        };
        let mut s = library(&[0, 1, 2]);
        s.load_project_archive(&plain).unwrap();
        s.edit_block(NodeId(1), 0, "Music \u{f001}.".into())
            .unwrap();
        assert_printed_fallback(&mut s, true);
        let printed = s.compiled_pdf(1).unwrap().to_vec();
        let key = s.archive_font_key();
        assert_eq!(key.len(), 1);
        match state {
            "undo" => {
                s.edit_block(NodeId(1), 0, "Plain.".into()).unwrap();
            }
            "redo" => {
                s.undo().unwrap();
            }
            _ => {}
        }
        let remove = |s: &mut QuireSession, name: &str| {
            let plan = s.prepare_font_removal(&[name.into()], None, None).unwrap();
            s.apply_font_removal(plan);
        };
        remove(&mut s, first);
        if state != "live" {
            assert!(s.archive_font_key().is_empty());
            if state == "undo" {
                s.undo().unwrap();
            } else {
                s.redo().unwrap();
            }
        }
        assert_printed_fallback(&mut s, true);
        assert!(s.compiled_pdf(1).unwrap() == printed);
        assert_eq!(s.archive_font_key(), key);
        let archive = s.export_project_archive().unwrap();
        let fonts = import_project_archive(&archive).unwrap().custom_fonts;
        assert_eq!(fonts.items.len(), 1);
        assert!(fonts.items[&AssetId(key[0].0.clone())].bytes == *selected);
        for aliases in [&[][..], &[1], &[0, 1], &[0, 1, 2]] {
            let mut recipient = library(aliases);
            recipient.load_project_archive(&archive).unwrap();
            assert_printed_fallback(&mut recipient, true);
            assert!(recipient.compiled_pdf(1).unwrap() == printed);
            assert_eq!(recipient.archive_font_key(), key);
        }
        remove(&mut s, last);
        assert_eq!(s.archive_font_key(), key);
        assert_printed_fallback(&mut s, true);
        assert!(s.compiled_pdf(1).unwrap() == printed);
    }
}

#[test]
fn archives_keep_font_fallbacks_only_when_the_book_uses_them() {
    let regular = common::load_test_font_bytes().expect("bundled regular");
    let fallback = portable_fallback_font();
    let mut author = QuireSession::new();
    author.add_font_bytes(regular.clone());
    author.add_user_font_bytes("Fallback.ttf", fallback.clone());
    let mut work = portable_make_work();
    let seed = |work: Work| export_project_archive(&Project::from_work(work)).unwrap();
    author.load_project_archive(&seed(work.clone())).unwrap();
    let plain = author.export_project_archive_with_report().unwrap();
    assert!(
        import_project_archive(&plain.bytes)
            .unwrap()
            .custom_fonts
            .items
            .is_empty()
    );

    let mut recipient = QuireSession::new();
    recipient.add_font_bytes(regular);
    recipient.load_project_archive(&plain.bytes).unwrap();
    assert_printed_fallback(&mut recipient, false);

    let mut illustrated = work.clone();
    illustrated.assets.insert("figure", "image/png", vec![1]);
    let figure = AssetId("figure".into());
    illustrated.tree[0]
        .blocks
        .push(Block::BlockQuote(vec![Block::Image {
            asset_id: figure.clone(),
            alt: "Illustration".into(),
            caption: None,
        }]));
    let mut project = Project::from_work(illustrated);
    let mut spec = quire_core::model::ImageSpec::default();
    let key = quire_core::model::ImageSpec::occurrence_key_path(NodeId(1), &[1, 0]);
    spec.occurrence_caption_overrides
        .insert(key, "Music \u{f001}".into());
    project.image_overrides.insert(figure.clone(), spec);
    for (placement, count) in [
        (quire_core::model::ImagePlacement::Inline, 1),
        (quire_core::model::ImagePlacement::Hidden, 0),
    ] {
        project.image_overrides.get_mut(&figure).unwrap().placement = placement;
        author
            .load_project_archive(&export_project_archive(&project).unwrap())
            .unwrap();
        let archive = author.export_project_archive().unwrap();
        assert_eq!(
            import_project_archive(&archive)
                .unwrap()
                .custom_fonts
                .items
                .len(),
            count
        );
    }

    work.tree[0].blocks.push(Block::paragraph(vec![Inline::Text(
        "Music \u{f001}".into(),
    )]));
    let source = seed(work);
    author.load_project_archive(&source).unwrap();
    recipient.load_project_archive(&source).unwrap();
    assert_eq!(
        recipient.project_archive_headroom_bytes().unwrap()
            - author.project_archive_headroom_bytes().unwrap(),
        fallback.len() as i64,
    );
    let headroom = author.project_archive_headroom_bytes().unwrap();
    for bytes in [
        author.export_project_archive().unwrap(),
        author.export_project_archive_with_report().unwrap().bytes,
    ] {
        author.load_project_archive(&bytes).unwrap();
        assert_eq!(author.project_archive_headroom_bytes().unwrap(), headroom);
        recipient.load_project_archive(&bytes).unwrap();
        assert!(
            recipient
                .font_families()
                .iter()
                .any(|f| f == "PortSystem Serif")
        );
        assert_printed_fallback(&mut recipient, true);
        let saved = recipient.export_project_archive().unwrap();
        assert_eq!(
            import_project_archive(&saved)
                .unwrap()
                .custom_fonts
                .items
                .len(),
            1
        );
    }

    recipient.load_project_archive(&source).unwrap();
    recipient.add_system_font_bytes("Fallback.ttf", fallback);
    let draft = recipient.export_project_archive().unwrap();
    assert!(
        import_project_archive(&draft)
            .unwrap()
            .custom_fonts
            .items
            .is_empty()
    );
    let portable = recipient.export_project_archive_with_report().unwrap();
    assert!(
        import_project_archive(&portable.bytes)
            .unwrap()
            .custom_fonts
            .is_empty(),
        "an automatic OS fallback is not a request to package the host's font collection"
    );

    // A system face with the same family but another style must not ride along
    // with a library fallback that the author actually supplied.
    let sibling = synthesize_test_system_font(
        &common::load_test_font_bytes().unwrap(),
        "PortSystem Serif",
        Some(0),
    );
    author.add_system_font_bytes("Regular.ttf", sibling);
    let saved = author.export_project_archive_with_report().unwrap();
    let fonts = import_project_archive(&saved.bytes).unwrap().custom_fonts;
    assert_eq!(fonts.items.len(), 1);
    assert!(fonts.get(&AssetId("Fallback.ttf".into())).is_some());
}

#[test]
fn portable_system_fonts_embed_licensed_and_skip_bundled_restricted_or_local_draft() {
    use quire_core::diagnostics::{SystemFontSkipReason, WarningCode, WarningDetail};
    use quire_core::session::TypographyPatch;
    use quire_core::typeset::FontRegistry;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    // 1. Permitted non-bundled system font embeds in `.quire` with zero warnings and compiles
    //    cleanly in a fresh session with NO system fonts installed.
    let mut shared = FontRegistry::new();
    assert!(shared.add_font_bytes(fx.base_ttf.clone()) > 0);
    assert!(shared.add_system_font_bytes("PortSystem-Regular.ttf", fx.permitted_ttf.clone()) > 0);
    assert!(shared.add_system_font_bytes("LockedFont-Regular.ttf", fx.restricted_ttf.clone()) > 0);

    let mut s_native = QuireSession::new();
    s_native.add_shared_fonts(&shared);
    s_native.load_project_archive(&fx.seed_archive).unwrap();

    // Default bundled Liberation Serif stays non-embedded.
    let default_export = s_native.export_project_archive_with_report().unwrap();
    assert!(default_export.structured_warnings.is_empty());
    assert!(
        import_project_archive(&default_export.bytes)
            .unwrap()
            .custom_fonts
            .is_empty(),
        "bundled Liberation Serif must not be embedded as a system font"
    );

    // Switch to permitted non-bundled system font -> embeds cleanly.
    s_native
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let permitted_export = s_native.export_project_archive_with_report().unwrap();
    assert!(
        permitted_export.structured_warnings.is_empty(),
        "permitted system font must export cleanly: {:?}",
        permitted_export.structured_warnings
    );
    let parsed_permitted = import_project_archive(&permitted_export.bytes).unwrap();
    assert_eq!(parsed_permitted.custom_fonts.items.len(), 1);
    assert_eq!(
        parsed_permitted
            .custom_fonts
            .items
            .values()
            .next()
            .unwrap()
            .bytes,
        fx.permitted_ttf
    );

    // Fresh recipient session (no OS fonts) opens the `.quire` and compiles without fallback.
    let mut s_remote = QuireSession::new();
    s_remote
        .load_project_archive(&permitted_export.bytes)
        .unwrap();
    assert!(
        s_remote
            .font_families()
            .iter()
            .any(|f| f.eq_ignore_ascii_case("PortSystem Serif")),
        "recipient must load embedded system font from .quire"
    );
    let compiled = s_remote.compile_and_inspect(1).unwrap();
    assert!(
        !compiled
            .structured_warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::FontFallback { .. }))),
        "recipient compile must not fall back from embedded system font: {:?}",
        compiled.structured_warnings
    );

    // 2. Restricted OS/2.fsType = 0x0002 system font is NOT embedded and emits a structured
    //    SystemFontNotEmbedded { reason: RestrictedLicense } warning.
    s_native
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("LockedFont Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let restricted_export = s_native.export_project_archive_with_report().unwrap();
    assert!(
        import_project_archive(&restricted_export.bytes)
            .unwrap()
            .custom_fonts
            .is_empty(),
        "restricted system font must not be embedded"
    );
    assert!(
        restricted_export.structured_warnings.iter().any(|w| {
            w.code == WarningCode::General
                && matches!(
                    &w.detail,
                    Some(WarningDetail::SystemFontNotEmbedded {
                        family,
                        reason: SystemFontSkipReason::RestrictedLicense
                    }) if family == "LockedFont Serif"
                )
        }),
        "expected SystemFontNotEmbedded(RestrictedLicense), got: {:?}",
        restricted_export.structured_warnings
    );

    // 3. User-library font takes precedence over a same-family OS system font without duplicating it,
    //    and if user_fonts provides only Regular while OS system_fonts provides Bold of the same
    //    family, export embeds user_fonts's Regular plus OS's Bold (skipping OS's duplicate Regular).
    s_native.add_system_font_bytes("PortSystem-Bold.ttf", fx.system_bold_ttf.clone());
    s_native.add_user_font_bytes("UserPortSystem.ttf", fx.user_override_ttf.clone());
    s_native
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let user_prec_export = s_native.export_project_archive_with_report().unwrap();
    assert!(user_prec_export.structured_warnings.is_empty());
    let parsed_user = import_project_archive(&user_prec_export.bytes).unwrap();
    assert_eq!(
        parsed_user.custom_fonts.items.len(),
        2,
        "export must embed user Regular + missing OS Bold without duplicating OS Regular"
    );
    let embedded_payloads: Vec<&[u8]> = parsed_user
        .custom_fonts
        .items
        .values()
        .map(|a| a.bytes.as_slice())
        .collect();
    assert!(embedded_payloads.contains(&fx.user_override_ttf.as_slice()));
    assert!(embedded_payloads.contains(&fx.system_bold_ttf.as_slice()));
    assert!(
        !embedded_payloads.contains(&fx.permitted_ttf.as_slice()),
        "OS Regular must be skipped when user_fonts already supplies Regular"
    );

    // 4. `export_project_archive()` (local draft / Bookshelf checkpoint path) omits OS system
    //    fonts while preserving user_fonts and archive_fonts.
    let mut s_local = QuireSession::new();
    s_local.add_shared_fonts(&shared);
    s_local.load_project_archive(&fx.seed_archive).unwrap();
    s_local
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let local_checkpoint = s_local.export_project_archive().unwrap();
    assert!(
        import_project_archive(&local_checkpoint)
            .unwrap()
            .custom_fonts
            .is_empty(),
        "local checkpoint/draft export must not embed OS system fonts"
    );

    // A restricted OS system font blocks a lower-priority duplicate OS file for the same exact
    // face from being silently embedded in its place.
    let dup_permitted_locked =
        synthesize_test_system_font(&fx.base_ttf, "LockedFont Serif", Some(0x0000));
    let mut s_dup_locked = QuireSession::new();
    s_dup_locked.add_system_font_bytes("FirstLocked.ttf", fx.restricted_ttf.clone());
    s_dup_locked.add_system_font_bytes("SecondPermitted.ttf", dup_permitted_locked);
    s_dup_locked.load_project_archive(&fx.seed_archive).unwrap();
    s_dup_locked
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("LockedFont Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let dup_locked_export = s_dup_locked.export_project_archive_with_report().unwrap();
    assert!(
        import_project_archive(&dup_locked_export.bytes)
            .unwrap()
            .custom_fonts
            .is_empty(),
        "lower-priority duplicate OS face must not be embedded after higher-priority restricted face was skipped"
    );
    assert!(
        dup_locked_export
            .structured_warnings
            .iter()
            .any(|w| matches!(
                &w.detail,
                Some(WarningDetail::SystemFontNotEmbedded {
                    family,
                    reason: SystemFontSkipReason::RestrictedLicense
                }) if family == "LockedFont Serif"
            ))
    );

    // Oversized permitted system font triggers `SystemFontNotEmbedded { reason: TooLarge }`.
    let mut huge_ttf = synthesize_test_system_font(&fx.base_ttf, "HugeSystem Serif", Some(0x0000));
    huge_ttf.resize(quire_core::archive::MAX_ARCHIVE_ENTRY_BYTES + 16, 0);
    let mut s_huge = QuireSession::new();
    assert!(s_huge.add_system_font_bytes("HugeSystem.ttf", huge_ttf) > 0);
    s_huge.load_project_archive(&fx.seed_archive).unwrap();
    s_huge
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("HugeSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let huge_export = s_huge.export_project_archive_with_report().unwrap();
    assert!(
        import_project_archive(&huge_export.bytes)
            .unwrap()
            .custom_fonts
            .is_empty()
    );
    assert!(
        huge_export.structured_warnings.iter().any(|w| {
            matches!(
                &w.detail,
                Some(WarningDetail::SystemFontNotEmbedded {
                    family,
                    reason: SystemFontSkipReason::TooLarge
                }) if family == "HugeSystem Serif"
            )
        }),
        "expected TooLarge warning, got: {:?}",
        huge_export.structured_warnings
    );
}

#[test]
fn portable_system_fonts_archive_beats_os_and_variable_fonts() {
    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    assert!(
        fx.wide_only_pages > fx.sender_pages,
        "test setup expects halved unitsPerEm to increase page count ({} vs {})",
        fx.wide_only_pages,
        fx.sender_pages
    );

    // Archive-embedded font wins over a different-metrics OS system font of the same family,
    // and priority (`user_fonts > archive_fonts > system_fonts`) stays deterministic across
    // `clear_fonts()` + reload.
    let mut s_receiver = QuireSession::new();
    s_receiver.add_system_font_bytes("PortSystem-Wide.ttf", fx.wide_metrics_ttf.clone());
    s_receiver.load_project_archive(&fx.portable_quire).unwrap();
    assert_eq!(
        s_receiver.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "archive-embedded font must take priority over same-family OS system font"
    );
    s_receiver.clear_fonts();
    s_receiver.add_system_font_bytes("PortSystem-Wide.ttf", fx.wide_metrics_ttf.clone());
    assert_eq!(
        s_receiver.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "reloading OS system fonts mid-session must preserve archive > system priority"
    );
    s_receiver.add_user_font_bytes("UserWide.ttf", fx.wide_metrics_ttf.clone());
    assert_eq!(
        s_receiver.compile_and_inspect(1).unwrap().total_pages,
        fx.wide_only_pages,
        "explicit user library font must take priority over archive font"
    );

    // Archive static font beats an OS system variable font of the same family even when the
    // variable font's default instance weight differs from 400.
    for default_w in [400u32, 300u32] {
        let wide_variable_ttf = add_fvar_table(&fx.wide_metrics_ttf, default_w);
        let mut s_var_receiver = QuireSession::new();
        s_var_receiver.add_system_font_bytes("PortSystem-Variable.ttf", wide_variable_ttf);
        s_var_receiver
            .load_project_archive(&fx.portable_quire)
            .unwrap();
        assert_eq!(
            s_var_receiver.compile_and_inspect(1).unwrap().total_pages,
            fx.sender_pages,
            "archive static font must win over OS system variable font (default weight {default_w})"
        );
    }
}

#[test]
fn portable_system_fonts_fail_closed_on_malformed_os2_and_ttc_tables() {
    use quire_core::typeset::FontRegistry;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    let patch_os2_len = |src: &[u8], new_len: u32| -> Vec<u8> {
        let mut copy = src.to_vec();
        let n = u16::from_be_bytes([copy[4], copy[5]]) as usize;
        for i in 0..n {
            let rec = 12 + i * 16;
            if &copy[rec..rec + 4] == b"OS/2" {
                copy[rec + 12..rec + 16].copy_from_slice(&new_len.to_be_bytes());
                break;
            }
        }
        copy
    };
    let patch_os2_offset = |src: &[u8], new_off: u32| -> Vec<u8> {
        let mut copy = src.to_vec();
        let n = u16::from_be_bytes([copy[4], copy[5]]) as usize;
        for i in 0..n {
            let rec = 12 + i * 16;
            if &copy[rec..rec + 4] == b"OS/2" {
                copy[rec + 8..rec + 12].copy_from_slice(&new_off.to_be_bytes());
                break;
            }
        }
        copy
    };
    let trunc_restricted = patch_os2_len(&fx.restricted_ttf, 60);
    let mut reg_trunc = FontRegistry::new();
    assert!(reg_trunc.add_system_font_bytes("TruncRestricted.ttf", trunc_restricted.clone()) > 0);
    assert!(
        !reg_trunc.system_fonts()[0].embed_permitted(),
        "truncated 60-byte OS/2 table with fsType=0x0002 must fail closed"
    );

    // Unsorted table directory with truncated restricted OS/2 (binary search misses it; linear scan catches it).
    let mut unsorted_trunc = trunc_restricted;
    let n_tabs = u16::from_be_bytes([unsorted_trunc[4], unsorted_trunc[5]]) as usize;
    if n_tabs >= 2 {
        let mut first = [0u8; 16];
        let mut last = [0u8; 16];
        let last_off = 12 + (n_tabs - 1) * 16;
        first.copy_from_slice(&unsorted_trunc[12..28]);
        last.copy_from_slice(&unsorted_trunc[last_off..last_off + 16]);
        unsorted_trunc[12..28].copy_from_slice(&last);
        unsorted_trunc[last_off..last_off + 16].copy_from_slice(&first);
    }
    let mut reg_unsorted = FontRegistry::new();
    if reg_unsorted.add_system_font_bytes("UnsortedTrunc.ttf", unsorted_trunc) > 0 {
        assert!(
            !reg_unsorted.system_fonts()[0].embed_permitted(),
            "unsorted directory with truncated restricted OS/2 must fail closed"
        );
    }

    // OOB OS/2 offset past EOF and overflowing offset+len must fail closed.
    let oob_os2 = patch_os2_offset(&fx.restricted_ttf, (fx.restricted_ttf.len() as u32) + 4096);
    let mut reg_oob = FontRegistry::new();
    assert!(reg_oob.add_system_font_bytes("OobOs2.ttf", oob_os2) > 0);
    assert!(
        !reg_oob.system_fonts()[0].embed_permitted(),
        "OS/2 record pointing past EOF must fail closed"
    );

    let overflow_os2 = patch_os2_offset(&fx.restricted_ttf, u32::MAX - 4);
    let mut reg_ovf = FontRegistry::new();
    assert!(reg_ovf.add_system_font_bytes("OverflowOs2.ttf", overflow_os2) > 0);
    assert!(
        !reg_ovf.system_fonts()[0].embed_permitted(),
        "OS/2 record with overflowing offset+len must fail closed"
    );

    let unreadable_os2 = patch_os2_len(&fx.permitted_ttf, 6);
    let mut reg_short = FontRegistry::new();
    assert!(reg_short.add_system_font_bytes("ShortOs2.ttf", unreadable_os2) > 0);
    assert!(
        !reg_short.system_fonts()[0].embed_permitted(),
        "unreadable <10-byte OS/2 table must fail closed"
    );

    let bitmap_only = synthesize_test_system_font(&fx.base_ttf, "BitmapOnly Serif", Some(0x0200));
    let mut reg_bmp = FontRegistry::new();
    assert!(reg_bmp.add_system_font_bytes("BitmapOnly.ttf", bitmap_only) > 0);
    assert!(
        !reg_bmp.system_fonts()[0].embed_permitted(),
        "bitmap-only 0x0200 fsType must deny outline embedding"
    );

    // Valid 2-face TrueType Collection combining permitted + restricted faces fails closed.
    let mixed_ttc = build_two_face_ttc(&fx.permitted_ttf, &fx.restricted_ttf);
    let mut reg_ttc = FontRegistry::new();
    assert_eq!(reg_ttc.add_system_font_bytes("MixedColl.ttc", mixed_ttc), 2);
    assert_eq!(reg_ttc.system_fonts()[0].mime, "font/collection");
    assert!(
        !reg_ttc.system_fonts()[0].embed_permitted(),
        "TTC containing any restricted face must not be embedded"
    );

    // TTC with out-of-bounds offset is rejected outright, and corrupt second face fails closed.
    let mut oob_face_ttc = build_two_face_ttc(&fx.permitted_ttf, &fx.permitted_ttf);
    let bad_off = (oob_face_ttc.len() as u32) + 999;
    oob_face_ttc[16..20].copy_from_slice(&bad_off.to_be_bytes());
    let mut reg_oob_ttc = FontRegistry::new();
    assert_eq!(
        reg_oob_ttc.add_system_font_bytes("OobSecondFace.ttc", oob_face_ttc),
        0,
        "TTC with out-of-bounds face offset must be rejected outright"
    );

    let mut unparsable_face_ttc = build_two_face_ttc(&fx.permitted_ttf, &fx.permitted_ttf);
    let off_b = u32::from_be_bytes([
        unparsable_face_ttc[16],
        unparsable_face_ttc[17],
        unparsable_face_ttc[18],
        unparsable_face_ttc[19],
    ]) as usize;
    unparsable_face_ttc[off_b..off_b + 4].copy_from_slice(b"BAD!");
    let mut reg_bad_ttc = FontRegistry::new();
    assert_eq!(
        reg_bad_ttc.add_system_font_bytes("BadSecondFace.ttc", unparsable_face_ttc),
        1
    );
    assert!(
        !reg_bad_ttc.system_fonts()[0].embed_permitted(),
        "TTC with an unparsable second face must fail closed"
    );

    // Non-ASCII Unicode case-folding in FontRegistry lookups (`has_family` and `family_has_bold`).
    let patch_unicode_family = |src: &[u8]| -> Vec<u8> {
        let mut out = src.to_vec();
        let old_utf16: Vec<u8> = "Liberation Serif"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        let new_utf16: Vec<u8> = "École Test Serif"
            .encode_utf16()
            .flat_map(u16::to_be_bytes)
            .collect();
        assert_eq!(old_utf16.len(), new_utf16.len());
        let old_mac = b"Liberation Serif";
        let new_mac = b"\x83cole Test Serif"; // MacRoman 0x83 = 'É'
        let n = u16::from_be_bytes([out[4], out[5]]) as usize;
        for i in 0..n {
            let rec = 12 + i * 16;
            if &out[rec..rec + 4] == b"name" {
                let off =
                    u32::from_be_bytes([out[rec + 8], out[rec + 9], out[rec + 10], out[rec + 11]])
                        as usize;
                let len = u32::from_be_bytes([
                    out[rec + 12],
                    out[rec + 13],
                    out[rec + 14],
                    out[rec + 15],
                ]) as usize;
                let slice = &mut out[off..off + len];
                for pos in 0..=slice.len().saturating_sub(old_mac.len()) {
                    if &slice[pos..pos + old_mac.len()] == old_mac {
                        slice[pos..pos + old_mac.len()].copy_from_slice(new_mac);
                    }
                }
                for pos in 0..=slice.len().saturating_sub(old_utf16.len()) {
                    if &slice[pos..pos + old_utf16.len()] == old_utf16.as_slice() {
                        slice[pos..pos + old_utf16.len()].copy_from_slice(&new_utf16);
                    }
                }
            }
        }
        out
    };
    let ecole_reg = patch_unicode_family(&fx.base_ttf);
    let ecole_bold = patch_unicode_family(&fx.bold_base);
    let mut reg_unicode = FontRegistry::new();
    assert!(reg_unicode.add_font_bytes(ecole_reg) > 0);
    assert!(reg_unicode.add_font_bytes(ecole_bold) > 0);
    assert!(reg_unicode.has_family("École Test Serif"));
    assert!(reg_unicode.has_family("ÉCOLE TEST SERIF"));
    assert!(reg_unicode.has_family("école test serif"));
    assert!(reg_unicode.family_has_bold("ÉCOLE TEST SERIF"));
    assert!(reg_unicode.family_has_bold("école test serif"));
}

#[test]
fn deleting_library_overrides_preserves_exact_face_precedence_through_undo_and_reopen() {
    use quire_core::session::TypographyPatch;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };
    assert_ne!(fx.sender_pages, fx.wide_only_pages);
    let shared = build_two_face_ttc(
        &fx.wide_metrics_ttf,
        &synthesize_test_system_font(&fx.base_ttf, "OtherFam   Serif", Some(0)),
    );
    for (name, bytes) in [
        ("PortSystem-Regular.ttf", &fx.wide_metrics_ttf),
        ("Zeta.ttf", &fx.wide_metrics_ttf),
        ("~sys2-Mixed.ttc", &shared),
        ("Ärger.ttc", &fx.wide_plus_bold_ttc),
    ] {
        let mut s = QuireSession::new();
        s.add_font_bytes(fx.base_ttf.clone());
        s.load_project_archive(&fx.portable_quire).unwrap();
        assert_eq!(
            s.compile_and_inspect(1).unwrap().total_pages,
            fx.sender_pages
        );
        assert!(s.add_user_font_bytes(name, bytes.clone()) > 0);
        let version = s.state_version();
        let before = s.archive_font_key();
        assert_eq!(before.len(), 1);
        assert_eq!(
            s.compile_and_inspect(1).unwrap().total_pages,
            fx.wide_only_pages
        );
        let filenames = [name.to_owned()];
        drop(
            s.prepare_font_removal(&filenames, Some(version), None)
                .unwrap(),
        );
        assert_eq!(s.state_version(), version);
        assert_eq!(s.archive_font_key(), before);
        let removal = s
            .prepare_font_removal(&filenames, Some(version), None)
            .unwrap();
        s.apply_font_removal(removal);
        assert_eq!(s.archive_font_key(), before, "{name}");
        assert_eq!(
            s.compile_and_inspect(1).unwrap().total_pages,
            fx.wide_only_pages
        );
        s.set_typography(
            1,
            TypographyPatch {
                font_family: Some("Liberation Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(
            s.archive_font_key().is_empty(),
            "{name}: {:?}",
            s.archive_font_key()
        );
        s.undo().unwrap();
        assert_eq!(s.archive_font_key(), before);
        let archive = s.export_project_archive().unwrap();
        let mut reopened = QuireSession::new();
        reopened.load_project_archive(&archive).unwrap();
        assert_eq!(reopened.archive_font_key(), before);
        assert_eq!(
            reopened.compile_and_inspect(1).unwrap().total_pages,
            fx.wide_only_pages
        );
    }
}

#[test]
fn portable_system_fonts_preserve_ttc_precedence_and_single_face_ordering() {
    use quire_core::session::TypographyPatch;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    // Archive holds Regular; OS has an alphabetically earlier `.ttc` containing wide Regular + Bold.
    // Saving embeds the `.ttc` for uncovered Bold, and reopening preserves Regular's exact pagination.
    let mut s_supp = QuireSession::new();
    s_supp.add_system_font_bytes("A_SystemColl.ttc", fx.wide_plus_bold_ttc.clone());
    s_supp.load_project_archive(&fx.portable_quire).unwrap();
    assert_eq!(
        s_supp.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "before re-export, archive Regular must beat OS A_SystemColl.ttc Regular"
    );
    let reexported_supp = s_supp.export_project_archive_with_report().unwrap().bytes;
    let mut s_supp_reopen = QuireSession::new();
    s_supp_reopen
        .load_project_archive(&reexported_supp)
        .unwrap();
    assert_eq!(
        s_supp_reopen.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "reopening an archive with a supplemental .ttc must preserve the original Regular face"
    );

    // Non-ASCII user collection filename (`Ärger.ttc`, sorting after `~sys-` in UTF-8) still beats
    // a supplemental `~sys-` OS collection after reopen.
    let user_normal_coll = build_two_face_ttc(
        &fx.permitted_ttf,
        &synthesize_test_system_font(&fx.base_ttf, "OtherFam   Serif", Some(0x0000)),
    );
    let mut s_non_ascii = QuireSession::new();
    s_non_ascii.add_user_font_bytes("Ärger.ttc", user_normal_coll);
    s_non_ascii.add_system_font_bytes("SystemColl.ttc", fx.wide_plus_bold_ttc.clone());
    s_non_ascii.load_project_archive(&fx.multi_seed).unwrap();
    s_non_ascii
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        s_non_ascii.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages
    );
    let non_ascii_archive = s_non_ascii
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let mut s_non_ascii_reopen = QuireSession::new();
    s_non_ascii_reopen
        .load_project_archive(&non_ascii_archive)
        .unwrap();
    assert_eq!(
        s_non_ascii_reopen
            .compile_and_inspect(1)
            .unwrap()
            .total_pages,
        fx.sender_pages,
        "non-ASCII user collection sorting after '~' must still beat supplemental ~sys- collection on reopen"
    );

    // User-tier single-face-first ordering (`A_coll.ttc` + `Z_single.ttf`) matches archive-tier
    // ordering on sender and receiver.
    let mut s_single_first = QuireSession::new();
    s_single_first.add_user_font_bytes("A_coll.ttc", fx.wide_plus_bold_ttc.clone());
    s_single_first.add_user_font_bytes("Z_single.ttf", fx.permitted_ttf.clone());
    s_single_first.load_project_archive(&fx.multi_seed).unwrap();
    s_single_first
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let single_first_pages = s_single_first.compile_and_inspect(1).unwrap().total_pages;
    let single_first_archive = s_single_first
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let mut s_single_first_reopen = QuireSession::new();
    s_single_first_reopen
        .load_project_archive(&single_first_archive)
        .unwrap();
    assert_eq!(
        single_first_pages, fx.sender_pages,
        "user tier must apply single-face-first ordering"
    );
    assert_eq!(
        s_single_first_reopen
            .compile_and_inspect(1)
            .unwrap()
            .total_pages,
        single_first_pages,
        "user tier and archive tier must resolve A_coll.ttc + Z_single.ttf identically"
    );

    // User `Zeta.ttf` shadowing archive `Alpha.ttf` exports so the receiver uses `Zeta.ttf` rather
    // than reverting to alphabetically earlier `Alpha.ttf`.
    let mut s_arch_alpha = QuireSession::new();
    s_arch_alpha.add_user_font_bytes("Alpha.ttf", fx.wide_metrics_ttf.clone());
    s_arch_alpha.load_project_archive(&fx.multi_seed).unwrap();
    s_arch_alpha
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let alpha_archive = s_arch_alpha
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let mut s_zeta_sender = QuireSession::new();
    s_zeta_sender.add_user_font_bytes("Zeta.ttf", fx.permitted_ttf.clone());
    s_zeta_sender.load_project_archive(&alpha_archive).unwrap();
    assert_eq!(
        s_zeta_sender.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages
    );
    let zeta_exported = s_zeta_sender
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let mut s_zeta_receiver = QuireSession::new();
    s_zeta_receiver
        .load_project_archive(&zeta_exported)
        .unwrap();
    assert_eq!(
        s_zeta_receiver.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "receiver must preserve user Zeta.ttf over shadowed archive Alpha.ttf"
    );
}

#[test]
fn portable_system_fonts_keep_static_bold_and_variable_regular_distinct() {
    use quire_core::session::TypographyPatch;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    let normal_vf_ttf = add_fvar_table(&fx.permitted_ttf, 400);

    // Same-tier static Bold + variable Regular must not shadow each other regardless of filename
    // or registration order.
    for (bold_name, vf_name) in [("A-Bold.ttf", "B-VF.ttf"), ("B-Bold.ttf", "A-VF.ttf")] {
        let mut s_same_user = QuireSession::new();
        s_same_user.add_user_font_bytes(bold_name, fx.wide_bold_ttf.clone());
        s_same_user.add_user_font_bytes(vf_name, normal_vf_ttf.clone());
        s_same_user.load_project_archive(&fx.multi_seed).unwrap();
        s_same_user
            .set_typography(
                1,
                TypographyPatch {
                    font_family: Some("PortSystem Serif".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            s_same_user.compile_and_inspect(1).unwrap().total_pages,
            fx.sender_pages,
            "same-tier user static Bold ({bold_name}) must not shadow variable Regular ({vf_name})"
        );
    }

    for bold_first in [true, false] {
        let mut s_same_sys = QuireSession::new();
        if bold_first {
            s_same_sys.add_system_font_bytes("SysBold.ttf", fx.wide_bold_ttf.clone());
            s_same_sys.add_system_font_bytes("SysVF.ttf", normal_vf_ttf.clone());
        } else {
            s_same_sys.add_system_font_bytes("SysVF.ttf", normal_vf_ttf.clone());
            s_same_sys.add_system_font_bytes("SysBold.ttf", fx.wide_bold_ttf.clone());
        }
        s_same_sys.load_project_archive(&fx.multi_seed).unwrap();
        s_same_sys
            .set_typography(
                1,
                TypographyPatch {
                    font_family: Some("PortSystem Serif".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            s_same_sys.compile_and_inspect(1).unwrap().total_pages,
            fx.sender_pages,
            "same-tier system static Bold must not shadow variable Regular (bold_first={bold_first})"
        );
    }

    // Archive carrying `Abc-Bold.ttf` opened with user `Zed-VF.ttf` omits the shadowed bold on
    // re-export and matches sender pagination on reopen.
    let mut s_arch_bold = QuireSession::new();
    s_arch_bold.add_user_font_bytes("Abc-Bold.ttf", fx.wide_bold_ttf.clone());
    s_arch_bold.load_project_archive(&fx.multi_seed).unwrap();
    s_arch_bold
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let arch_with_bold = s_arch_bold
        .export_project_archive_with_report()
        .unwrap()
        .bytes;

    let mut s_vf_sender = QuireSession::new();
    s_vf_sender.add_user_font_bytes("Zed-VF.ttf", normal_vf_ttf.clone());
    s_vf_sender.load_project_archive(&arch_with_bold).unwrap();
    assert_eq!(
        s_vf_sender.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "sender user Zed-VF must beat archive Abc-Bold"
    );
    let vf_reexported = s_vf_sender
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let vf_parsed = import_project_archive(&vf_reexported).unwrap();
    assert_eq!(
        vf_parsed.custom_fonts.items.len(),
        1,
        "shadowed archive Abc-Bold.ttf must be omitted on re-export; got: {:?}",
        vf_parsed.custom_fonts.items.keys().collect::<Vec<_>>()
    );
    assert!(
        vf_parsed
            .custom_fonts
            .items
            .contains_key(&AssetId("Zed-VF.ttf".into())),
        "re-exported archive must contain only Zed-VF.ttf"
    );
    let mut s_vf_receiver = QuireSession::new();
    s_vf_receiver.load_project_archive(&vf_reexported).unwrap();
    assert_eq!(
        s_vf_receiver.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "reopened archive must match sender user Zed-VF pagination"
    );

    // Same-tier single-face static Bold + multi-face collection variable Regular stay distinct in
    // both user and system tiers across export and reopen.
    let other_fam_ttf = synthesize_test_system_font(&fx.base_ttf, "OtherFam   Serif", Some(0x0000));
    let normal_vf_ttc = build_two_face_ttc(&normal_vf_ttf, &other_fam_ttf);
    let mut s_coll_user = QuireSession::new();
    s_coll_user.add_user_font_bytes("SysBold.ttf", fx.wide_bold_ttf.clone());
    s_coll_user.add_user_font_bytes("SysVF.ttc", normal_vf_ttc.clone());
    s_coll_user.load_project_archive(&fx.multi_seed).unwrap();
    s_coll_user
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        s_coll_user.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "user-tier single-face SysBold.ttf must not shadow same-tier collection SysVF.ttc"
    );
    let coll_user_archive = s_coll_user
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    assert_eq!(
        import_project_archive(&coll_user_archive)
            .unwrap()
            .custom_fonts
            .items
            .len(),
        2,
        "user-tier export must embed both SysBold.ttf and SysVF.ttc"
    );
    let mut s_coll_user_reopen = QuireSession::new();
    s_coll_user_reopen
        .load_project_archive(&coll_user_archive)
        .unwrap();
    assert_eq!(
        s_coll_user_reopen
            .compile_and_inspect(1)
            .unwrap()
            .total_pages,
        fx.sender_pages,
        "reopened archive must preserve SysVF.ttc Regular alongside single-face SysBold.ttf"
    );

    let mut s_coll_sys = QuireSession::new();
    s_coll_sys.add_system_font_bytes("SysBold.ttf", fx.wide_bold_ttf.clone());
    s_coll_sys.add_system_font_bytes("SysVF.ttc", normal_vf_ttc);
    s_coll_sys.load_project_archive(&fx.multi_seed).unwrap();
    s_coll_sys
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        s_coll_sys.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "system-tier single-face SysBold.ttf must not shadow same-tier collection SysVF.ttc"
    );
    let coll_sys_archive = s_coll_sys
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    assert_eq!(
        import_project_archive(&coll_sys_archive)
            .unwrap()
            .custom_fonts
            .items
            .len(),
        2,
        "system-tier export must embed both SysBold.ttf and SysVF.ttc"
    );
    let mut s_coll_sys_reopen = QuireSession::new();
    s_coll_sys_reopen
        .load_project_archive(&coll_sys_archive)
        .unwrap();
    assert_eq!(
        s_coll_sys_reopen
            .compile_and_inspect(1)
            .unwrap()
            .total_pages,
        fx.sender_pages,
        "reopened archive exported from system tier must preserve SysVF.ttc alongside SysBold.ttf"
    );
}

#[test]
fn portable_system_fonts_assign_layered_supplemental_ranks_and_escape_prefix() {
    use quire_core::session::TypographyPatch;

    let Some(fx) = portable_font_fixtures() else {
        return;
    };

    // Layered supplemental ranks: user `U.ttf` (Regular) + archive `Zarch.ttc` (wide Regular +
    // normal Bold) + OS `Asys.ttc` (wide Bold + Italic) emit distinct supplemental rank prefixes
    // (`~sys-Zarch.ttc`, `~sys2-Asys.ttc`) so Bold stays normal on reopen.
    let system_italic_ttf =
        synthesize_test_system_font(&fx.italic_base, "PortSystem Serif", Some(0x0000));
    let mut bold_work = portable_make_work();
    bold_work.tree[0].blocks = (0..12)
        .map(|_| {
            Block::paragraph(vec![Inline::Strong(vec![Inline::Text(
                fx.long_prose.clone(),
            )])])
        })
        .collect();
    let bold_seed = export_project_archive(&Project::from_work(bold_work)).unwrap();

    let mut s_bold_wide = QuireSession::new();
    s_bold_wide.add_user_font_bytes("WideBold.ttf", fx.wide_bold_ttf.clone());
    s_bold_wide.load_project_archive(&bold_seed).unwrap();
    s_bold_wide
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let bold_wide_pages = s_bold_wide.compile_and_inspect(1).unwrap().total_pages;

    let mut s_zarch_seed = QuireSession::new();
    s_zarch_seed.add_user_font_bytes("Zarch.ttc", fx.wide_plus_bold_ttc.clone());
    s_zarch_seed.load_project_archive(&bold_seed).unwrap();
    s_zarch_seed
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let bold_normal_pages = s_zarch_seed.compile_and_inspect(1).unwrap().total_pages;
    assert!(
        bold_wide_pages > bold_normal_pages,
        "test setup expects wide Bold to produce more pages ({bold_wide_pages} vs {bold_normal_pages})"
    );
    let zarch_archive = s_zarch_seed
        .export_project_archive_with_report()
        .unwrap()
        .bytes;

    let asys_ttc = build_two_face_ttc(&fx.wide_bold_ttf, &system_italic_ttf);
    let mut s_layered_sender = QuireSession::new();
    s_layered_sender.add_user_font_bytes("U.ttf", fx.permitted_ttf.clone());
    s_layered_sender.add_system_font_bytes("Asys.ttc", asys_ttc);
    s_layered_sender
        .load_project_archive(&zarch_archive)
        .unwrap();
    assert_eq!(
        s_layered_sender.compile_and_inspect(1).unwrap().total_pages,
        bold_normal_pages,
        "sender must resolve Bold from archive Zarch.ttc over OS Asys.ttc"
    );
    let layered_archive = s_layered_sender
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let layered_parsed = import_project_archive(&layered_archive).unwrap();
    let layered_keys: Vec<&str> = layered_parsed
        .custom_fonts
        .items
        .keys()
        .map(|id| id.0.as_str())
        .collect();
    assert_eq!(
        layered_keys,
        vec!["U.ttf", "~sys-Zarch.ttc", "~sys2-Asys.ttc"],
        "layered supplemental fonts must export with ascending distinct rank prefixes"
    );
    let mut s_layered_reopen = QuireSession::new();
    s_layered_reopen
        .load_project_archive(&layered_archive)
        .unwrap();
    assert_eq!(
        s_layered_reopen.compile_and_inspect(1).unwrap().total_pages,
        bold_normal_pages,
        "reopened layered archive must preserve rank-1 ~sys-Zarch.ttc Bold over rank-2 ~sys2-Asys.ttc Bold"
    );

    // User fonts `v.ttf` (normal) + `~sys-A.ttf` (wide) preserve `v.ttf < ~sys-A.ttf` order across
    // export and reopen, and a solo user `~sys-A.ttf` beats OS `~sys-`.
    let mut s_sys_prefix = QuireSession::new();
    s_sys_prefix.add_user_font_bytes("v.ttf", fx.permitted_ttf.clone());
    s_sys_prefix.add_user_font_bytes("~sys-A.ttf", fx.wide_metrics_ttf.clone());
    s_sys_prefix.load_project_archive(&fx.multi_seed).unwrap();
    s_sys_prefix
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        s_sys_prefix.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "sender user tier must resolve v.ttf before ~sys-A.ttf"
    );
    let prefix_archive = s_sys_prefix
        .export_project_archive_with_report()
        .unwrap()
        .bytes;
    let prefix_parsed = import_project_archive(&prefix_archive).unwrap();
    let prefix_keys: Vec<&str> = prefix_parsed
        .custom_fonts
        .items
        .keys()
        .map(|id| id.0.as_str())
        .collect();
    assert_eq!(
        prefix_keys,
        vec!["v.ttf", "~sys~-A.ttf"],
        "escaping literal ~sys- user file must preserve v.ttf < ~sys~-A.ttf order"
    );
    let mut s_prefix_reopen = QuireSession::new();
    s_prefix_reopen
        .load_project_archive(&prefix_archive)
        .unwrap();
    assert_eq!(
        s_prefix_reopen.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "reopened archive must preserve v.ttf before escaped ~sys~-A.ttf"
    );

    let mut s_solo = QuireSession::new();
    s_solo.add_user_font_bytes("~sys-A.ttf", fx.permitted_ttf.clone());
    s_solo.add_system_font_bytes("A_SystemColl.ttc", fx.wide_plus_bold_ttc.clone());
    s_solo.load_project_archive(&fx.multi_seed).unwrap();
    s_solo
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PortSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(
        s_solo.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages
    );
    let solo_archive = s_solo.export_project_archive_with_report().unwrap().bytes;
    let mut s_solo_reopen = QuireSession::new();
    s_solo_reopen.load_project_archive(&solo_archive).unwrap();
    assert_eq!(
        s_solo_reopen.compile_and_inspect(1).unwrap().total_pages,
        fx.sender_pages,
        "escaped rank-0 user ~sys-A.ttf must beat rank-1 supplemental ~sys-A_SystemColl.ttc on reopen"
    );
}

#[test]
fn lenient_work_fields_accept_every_json_type_without_failing_the_load() {
    use quire_core::diagnostics::{WarningCode, WarningDetail};
    use serde_json::{Value, json};

    let json_types = [
        json!(null),
        json!(true),
        json!(7),
        json!(-7),
        json!(1.5),
        json!("x"),
        json!([1, "a", {}]),
        json!({ "k": [null] }),
    ];
    let base = serde_json::to_value(Work {
        metadata: WorkMetadata {
            title: "Lenient".into(),
            ..Default::default()
        },
        ..Default::default()
    })
    .unwrap();
    // Parses through the same `serde_json` text reader the `.quire` manifest uses.
    let load = |patch: &dyn Fn(&mut Value)| -> Work {
        let mut work = base.clone();
        patch(&mut work);
        serde_json::from_str(&work.to_string()).expect("a lenient field never fails the load")
    };
    let decision = json!({
        "policy": "auto", "split_rule": "html_headings", "part_level": 1, "chapter_level": 2,
        "heading_counts": [0, 1, 2, 0, 0, 0], "part_count": 1, "chapter_count": 2,
        "untitled_chapters": 0, "untitled_parts": 0, "dropped_empty_subheadings": 0,
        "dropped_empty_sections": 0, "preamble": "front_matter"
    });
    assert!(
        load(&|w| w["structure_decision"] = decision.clone())
            .structure_decision
            .is_some()
    );
    type Accepts<'a> = &'a dyn Fn(&Value) -> bool;
    let uint = |v: &Value| v.as_u64().is_some();
    let never = |_: &Value| false;
    let decision_fields: [(&str, Accepts, bool); 12] = [
        ("policy", &never, true),
        ("split_rule", &never, true),
        ("part_level", &uint, false),
        ("chapter_level", &uint, false),
        ("heading_counts", &never, true),
        ("part_count", &uint, true),
        ("chapter_count", &uint, true),
        ("untitled_chapters", &uint, true),
        ("untitled_parts", &uint, true),
        ("dropped_empty_subheadings", &uint, true),
        ("dropped_empty_sections", &uint, false),
        ("preamble", &never, true),
    ];

    for v in &json_types {
        let top = load(&|w| {
            w["source_format"] = v.clone();
            w["structured_import_warnings"] = v.clone();
            w["structure_decision"] = v.clone();
        });
        assert_eq!(top.source_format, None, "source_format {v}");
        assert!(top.structured_import_warnings.is_empty(), "warnings {v}");
        assert!(top.structure_decision.is_none(), "structure_decision {v}");

        let warned = load(&|w| {
            w["structured_import_warnings"] = json!([
                { "code": v, "message": "kept", "detail": v, "source_file": v, "future": v },
                { "code": "general", "message": v },
            ]);
        });
        let kept = &warned.structured_import_warnings;
        assert_eq!(kept.len(), 1 + usize::from(v.is_string()), "{v}: {kept:?}");
        assert_eq!(kept[0].code, WarningCode::General, "{v}");
        assert_eq!(kept[0].message, "kept");
        assert_eq!(kept[0].detail, None, "{v}");
        assert_eq!(kept[0].source_file.as_deref(), v.as_str(), "{v}");

        let detail_cases: [(Value, bool); 4] = [
            (
                json!({ "kind": "epub_legacy_encoding", "path": v }),
                v.is_string(),
            ),
            (
                json!({ "kind": "markdown_links_stripped", "count": v }),
                uint(v),
            ),
            (
                json!({ "kind": "vertical_writing_fallback", "right_bound": v }),
                v.is_boolean(),
            ),
            (json!({ "kind": v }), false),
        ];
        for (detail, expect_some) in detail_cases {
            let loaded = load(&|w| {
                w["structured_import_warnings"] =
                    json!([{ "code": "general", "message": "m", "detail": detail.clone() }]);
            });
            let got: Option<&WarningDetail> = loaded.structured_import_warnings[0].detail.as_ref();
            assert_eq!(got.is_some(), expect_some, "{detail}: {got:?}");
        }

        for (field, accepts, required) in &decision_fields {
            let mut patched = decision.clone();
            patched[*field] = v.clone();
            let got = load(&|w| w["structure_decision"] = patched.clone()).structure_decision;
            assert_eq!(
                got.is_some(),
                accepts(v) || !required,
                "structure_decision.{field} = {v}: {got:?}"
            );
        }
    }
}

#[test]
fn lenient_quire_archive_tolerates_future_source_format_and_warning_variants() {
    use quire_core::diagnostics::{WarningCode, WarningDetail};
    use quire_core::model::SourceFormat;
    use std::io::Write;

    let work = Work {
        metadata: WorkMetadata {
            title: "Future Archive".into(),
            authors: vec!["Author".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Hello.".into())])],
            children: Vec::new(),
        }],
        source_format: Some(SourceFormat::Markdown),
        ..Default::default()
    };
    let archive_bytes = export_project_archive(&Project::from_work(work)).unwrap();

    // Rewrite `project.json` inside the `.quire` archive to inject an unknown future
    // `source_format`, a known warning, a known-code/unknown-detail future warning, and a
    // completely unknown future warning code.
    let mut zip_in = zip::ZipArchive::new(Cursor::new(archive_bytes)).unwrap();
    let mut manifest_str = String::new();
    std::io::Read::read_to_string(
        &mut zip_in.by_name("project.json").unwrap(),
        &mut manifest_str,
    )
    .unwrap();
    let mut manifest_val: serde_json::Value = serde_json::from_str(&manifest_str).unwrap();
    manifest_val["work"]["source_format"] = serde_json::json!("future_book_v9");
    manifest_val["work"]["structured_import_warnings"] = serde_json::json!([
        {
            "code": "general",
            "message": "known markdown links warning",
            "detail": { "kind": "markdown_links_stripped", "count": 3 },
            "source_file": "ch1.md"
        },
        {
            "code": "dropped_content",
            "message": "future detail variant with known code",
            "detail": { "kind": "future_widget_omitted", "widgets": 7 },
            "source_file": "ch2.md"
        },
        {
            "code": "future_unknown_warning_code",
            "message": "entry with future warning code maps to General without dropping",
            "detail": { "kind": "totally_new" }
        }
    ]);

    let mut out_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut out_buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("project.json", opts).unwrap();
        zw.write_all(serde_json::to_string(&manifest_val).unwrap().as_bytes())
            .unwrap();
        zw.finish().unwrap();
    }

    let loaded = import_project_archive(&out_buf.into_inner())
        .expect("future .quire archive with unknown SourceFormat/WarningDetail must open cleanly");
    let loaded_work = loaded.work().expect("literary work");
    assert_eq!(
        loaded_work.source_format, None,
        "unknown future SourceFormat maps leniently to None"
    );
    assert_eq!(
        loaded_work.structured_import_warnings.len(),
        3,
        "all 3 warnings must survive: known, unknown-detail, and unknown-code -> General"
    );
    assert_eq!(
        loaded_work.structured_import_warnings[0].detail,
        Some(WarningDetail::MarkdownLinksStripped { count: 3 })
    );
    assert_eq!(
        loaded_work.structured_import_warnings[0]
            .source_file
            .as_deref(),
        Some("ch1.md")
    );
    assert_eq!(
        loaded_work.structured_import_warnings[1].code,
        WarningCode::DroppedContent
    );
    assert_eq!(
        loaded_work.structured_import_warnings[1].message,
        "future detail variant with known code"
    );
    assert_eq!(loaded_work.structured_import_warnings[1].detail, None);
    assert_eq!(
        loaded_work.structured_import_warnings[1]
            .source_file
            .as_deref(),
        Some("ch2.md")
    );
    assert_eq!(
        loaded_work.structured_import_warnings[2].code,
        WarningCode::General
    );
    assert_eq!(
        loaded_work.structured_import_warnings[2].message,
        "entry with future warning code maps to General without dropping"
    );
    assert_eq!(loaded_work.structured_import_warnings[2].detail, None);

    // Non-string `source_format` (`123`) and non-array `structured_import_warnings` (`{}`)
    // must deserialize leniently without failing archive load.
    manifest_val["work"]["source_format"] = serde_json::json!(123);
    manifest_val["work"]["structured_import_warnings"] = serde_json::json!({ "unexpected": true });
    let mut bad_types_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut bad_types_buf);
        let opts = zip::write::SimpleFileOptions::default();
        zw.start_file("project.json", opts).unwrap();
        zw.write_all(serde_json::to_string(&manifest_val).unwrap().as_bytes())
            .unwrap();
        zw.finish().unwrap();
    }
    let loaded_bad = import_project_archive(&bad_types_buf.into_inner())
        .expect("archive with non-string source_format and object warnings must open cleanly");
    let bad_work = loaded_bad.work().expect("literary work");
    assert_eq!(bad_work.source_format, None);
    assert!(bad_work.structured_import_warnings.is_empty());
}

#[test]
fn preformatted_blocks_survive_the_archive_and_retired_flattening_warnings_still_load() {
    use quire_core::diagnostics::WarningDetail;
    use std::io::Write;

    let code = Block::Preformatted {
        content: vec![
            Inline::Text("fn main() {".into()),
            Inline::LineBreak,
            Inline::Text("    let  x = 1;".into()),
            Inline::LineBreak,
            Inline::LineBreak,
            Inline::Strong(vec![Inline::Text("}".into())]),
        ],
        language: Some("rust".into()),
    };
    let plain = Block::Preformatted {
        content: vec![Inline::Text("  indented".into())],
        language: None,
    };
    let json = serde_json::to_value(&plain).unwrap();
    assert_eq!(
        json,
        serde_json::json!({ "type": "preformatted", "data": { "content": [{ "type": "text", "data": "  indented" }] } }),
        "an absent language is not serialized"
    );
    assert_eq!(serde_json::from_value::<Block>(json).unwrap(), plain);

    let blocks = vec![
        code.clone(),
        Block::BlockQuote(vec![plain.clone()]),
        Block::paragraph(vec![Inline::Text("After.".into())]),
    ];
    let work = Work {
        metadata: WorkMetadata {
            title: "Code".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: blocks.clone(),
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let archive_bytes = export_project_archive(&Project::from_work(work)).unwrap();
    let loaded = import_project_archive(&archive_bytes).unwrap();
    assert_eq!(loaded.work().unwrap().tree[0].blocks, blocks);

    // Archives written before code imported as preformatted text carry the retired notices.
    let mut zip_in = zip::ZipArchive::new(Cursor::new(archive_bytes)).unwrap();
    let mut manifest_str = String::new();
    std::io::Read::read_to_string(
        &mut zip_in.by_name("project.json").unwrap(),
        &mut manifest_str,
    )
    .unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&manifest_str).unwrap();
    manifest["work"]["structured_import_warnings"] = serde_json::json!([
        {
            "code": "general",
            "message": "2 fenced code block(s) imported as blockquotes",
            "detail": { "kind": "markdown_code_blocks_flattened", "count": 2 }
        },
        {
            "code": "general",
            "message": "1 preformatted block(s) imported as blockquotes",
            "detail": { "kind": "import_preformatted_blocks_flattened", "count": 1 }
        }
    ]);
    let mut out_buf = Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut out_buf);
        zw.start_file("project.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(serde_json::to_string(&manifest).unwrap().as_bytes())
            .unwrap();
        zw.finish().unwrap();
    }
    let old = import_project_archive(&out_buf.into_inner()).expect("old archive loads");
    let details: Vec<_> = old
        .work()
        .unwrap()
        .structured_import_warnings
        .iter()
        .map(|w| w.detail.clone())
        .collect();
    assert_eq!(
        details,
        vec![
            Some(WarningDetail::MarkdownCodeBlocksFlattened { count: 2 }),
            Some(WarningDetail::ImportPreformattedBlocksFlattened { count: 1 }),
        ]
    );
}

#[test]
fn markdown_export_roundtrip_zip_volume_and_pdf_rejection() {
    use std::io::Read;

    use lopdf::dictionary;
    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::diagnostics::WarningDetail;
    use quire_core::error::SessionError;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat, ExportScope};
    use quire_core::importer::{Importer, MarkdownImporter};
    use quire_core::model::{ImagePlacement, ImageSpec};
    use quire_core::structure::PhysicalSplitSpec;

    let make_png = || -> Vec<u8> {
        let mut img = image::RgbImage::new(12, 8);
        for p in img.pixels_mut() {
            *p = image::Rgb([20, 60, 120]);
        }
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    };

    let png_bytes = make_png();
    let mut assets = AssetStore::default();
    let img_id = assets.insert("fig1.png", "image/png", png_bytes.clone());
    let hidden_id = assets.insert("hidden.png", "image/png", make_png());

    // 3-tier hierarchy triggers ExportMarkdownContainersFlattened; illustrated work triggers .zip.
    let work = Work {
        metadata: WorkMetadata {
            title: "Markdown Proof: Volume & Craft".into(),
            authors: vec!["Jane Austen".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Book,
            title: "Book One".into(),
            blocks: Vec::new(),
            children: vec![LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Volume,
                title: "Volume I".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(3),
                    kind: NodeKind::Part,
                    title: "Part I".into(),
                    blocks: Vec::new(),
                    children: vec![
                        LiteraryNode {
                            id: NodeId(4),
                            kind: NodeKind::Chapter,
                            title: "Chapter One".into(),
                            blocks: vec![
                                Block::paragraph(vec![
                                    Inline::Text("Opening with ".into()),
                                    Inline::Emphasis(vec![Inline::Text("italics".into())]),
                                    Inline::Text(" and ".into()),
                                    Inline::Strong(vec![Inline::Text("bold".into())]),
                                    Inline::Text(" and note".into()),
                                    Inline::Footnote(vec![Inline::Text("Footnote body.".into())]),
                                ]),
                                Block::SceneBreak,
                                Block::Heading {
                                    level: 2,
                                    content: vec![Inline::Text("Subheading".into())],
                                    align: None,
                                },
                                Block::BlockQuote(vec![Block::paragraph(vec![Inline::Text(
                                    "Quoted remark.".into(),
                                )])]),
                                Block::list(
                                    false,
                                    vec![
                                        vec![Inline::Text("First item".into())],
                                        vec![Inline::Text("Second item".into())],
                                    ],
                                ),
                                Block::Table {
                                    headers: vec![
                                        vec![Inline::Text("A".into())],
                                        vec![Inline::Text("B".into())],
                                    ],
                                    rows: vec![vec![
                                        vec![Inline::Text("1".into())],
                                        vec![Inline::Text("2".into())],
                                    ]],
                                },
                                Block::Image {
                                    asset_id: img_id.clone(),
                                    alt: "Harbor".into(),
                                    caption: Some("Harbor plate".into()),
                                },
                                Block::Image {
                                    asset_id: hidden_id.clone(),
                                    alt: "Hidden".into(),
                                    caption: None,
                                },
                            ],
                            children: Vec::new(),
                        },
                        LiteraryNode {
                            id: NodeId(5),
                            kind: NodeKind::Chapter,
                            title: "Chapter Two".into(),
                            blocks: vec![Block::paragraph(vec![Inline::Text(
                                "Second chapter prose.".into(),
                            )])],
                            children: Vec::new(),
                        },
                    ],
                }],
            }],
        }],
        assets,
        ..Default::default()
    };

    let mut project = Project::from_work(work);
    project.image_overrides.insert(
        hidden_id,
        ImageSpec {
            placement: ImagePlacement::Hidden,
            ..ImageSpec::default()
        },
    );

    let mut session = QuireSession::new();
    let seed = export_project_archive(&project).unwrap();
    session.load_project_archive(&seed).unwrap();

    // 1. Default Markdown export on illustrated book -> `.zip` with `manuscript.md` + `images/*`.
    let out = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::Markdown,
        )))
        .expect("export md zip");
    let CoreOutput::ManuscriptExported {
        bytes: zip_bytes,
        filename_ext,
        mime_type,
        hidden_images_omitted,
        structured_warnings,
        ..
    } = out
    else {
        panic!("expected ManuscriptExported");
    };
    assert_eq!(filename_ext, "zip");
    assert_eq!(mime_type, "application/zip");
    assert_eq!(hidden_images_omitted, 1);
    assert!(structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ExportMarkdownContainersFlattened { .. })
    )));
    assert!(structured_warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ExportHiddenImagesOmitted { count: 1 })
    )));

    let mut za = zip::ZipArchive::new(Cursor::new(&zip_bytes)).expect("open md zip");
    let mut md_text = String::new();
    za.by_name("manuscript.md")
        .expect("manuscript.md")
        .read_to_string(&mut md_text)
        .unwrap();
    assert!(md_text.starts_with("---\n"));
    assert!(md_text.contains("title: \"Markdown Proof: Volume & Craft\""));
    assert!(md_text.contains("authors:\n  - \"Jane Austen\""));
    assert!(md_text.contains("![Harbor](images/img-0001.png \"Harbor plate\")"));
    assert!(md_text.contains("[^1]"));
    let mut img_entry = Vec::new();
    za.by_name("images/img-0001.png")
        .expect("bundled image")
        .read_to_end(&mut img_entry)
        .unwrap();
    assert_eq!(img_entry, png_bytes);

    // Re-import manuscript.md via MarkdownImporter and confirm title, authors, chapters, and blocks survive.
    let reimported = MarkdownImporter
        .import(md_text.as_bytes())
        .expect("reimport markdown");
    assert_eq!(reimported.metadata.title, "Markdown Proof: Volume & Craft");
    assert_eq!(reimported.metadata.authors, vec!["Jane Austen".to_string()]);
    let leaves = reimported.reading_order_nodes();
    assert_eq!(leaves.len(), 2);
    assert_eq!(leaves[0].title, "Chapter One");
    assert_eq!(leaves[1].title, "Chapter Two");
    assert!(
        leaves[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::SceneBreak))
    );
    assert!(
        leaves[0]
            .blocks
            .iter()
            .any(|b| matches!(b, Block::Table { .. }))
    );

    // 2. `bundle_images: false` -> plain `.md` + ExportMarkdownImagesOmitted warning.
    let mut md_only_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown);
    md_only_args.bundle_images = false;
    let CoreOutput::ManuscriptExported {
        bytes: md_only_bytes,
        filename_ext: md_ext,
        mime_type: md_mime,
        structured_warnings: md_warns,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(md_only_args))
        .expect("export md only")
    else {
        panic!("expected ManuscriptExported");
    };
    assert_eq!(md_ext, "md");
    assert_eq!(md_mime, "text/markdown; charset=utf-8");
    assert!(md_only_bytes.starts_with(b"---\n"));
    assert!(md_warns.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::ExportMarkdownImagesOmitted { count: 1 })
    )));

    // 3. `ExportScope::Volume` on Volume 2 (no images) -> plain `.md` containing only Chapter Two.
    session
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(4)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(5)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    let mut vol2_args = ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown);
    vol2_args.scope = ExportScope::Volume;
    vol2_args.volume_id = Some(2);
    let CoreOutput::ManuscriptExported {
        bytes: vol2_md,
        filename_ext: vol2_ext,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(vol2_args))
        .expect("export vol2 md")
    else {
        panic!("expected ManuscriptExported");
    };
    assert_eq!(vol2_ext, "md");
    let vol2_str = String::from_utf8(vol2_md).unwrap();
    assert!(vol2_str.contains("Chapter Two"));
    assert!(!vol2_str.contains("Chapter One"));

    // 4. Invalid RFC 3339 `modified_utc` is rejected cleanly.
    let mut bad_ts = ExportManuscriptArgs::new(ExportManuscriptFormat::Epub);
    bad_ts.modified_utc = Some("not-a-timestamp".into());
    assert!(matches!(
        session.execute(CoreCommand::ExportManuscript(bad_ts)),
        Err(SessionError::InvalidInput(_))
    ));

    // 5. PDF projects are rejected with `UnsupportedForPdf` for every ExportManuscriptFormat.
    let mut pdf_doc = lopdf::Document::with_version("1.4");
    let pages_id = pdf_doc.new_object_id();
    let page_id = pdf_doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "MediaBox" => vec![0.into(), 0.into(), 396.into(), 612.into()],
    });
    pdf_doc.objects.insert(
        pages_id,
        lopdf::Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![page_id.into()],
            "Count" => 1,
        }),
    );
    let catalog_id = pdf_doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    pdf_doc.trailer.set("Root", catalog_id);
    let mut pdf_bytes = Vec::new();
    pdf_doc.save_to(&mut pdf_bytes).unwrap();

    let mut pdf_session = QuireSession::new();
    pdf_session
        .import_pdf(Some("sample.pdf"), pdf_bytes)
        .expect("import pdf");
    for fmt in [
        ExportManuscriptFormat::Epub,
        ExportManuscriptFormat::Docx,
        ExportManuscriptFormat::Markdown,
        ExportManuscriptFormat::TypstBundle,
    ] {
        let res = pdf_session.execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            fmt,
        )));
        assert!(
            matches!(res, Err(SessionError::UnsupportedForPdf(_))),
            "expected UnsupportedForPdf for {fmt:?}"
        );
    }
}

/// Clones a real TrueType font and patches its `OS/2` table `version` and `fsType` (and optionally
/// shrinks the recorded `OS/2` table length to simulate a truncated `OS/2` table).
fn patch_real_ttf_os2(
    base_ttf: &[u8],
    version: u16,
    fs_type: u16,
    override_len: Option<u32>,
) -> Vec<u8> {
    let mut out = base_ttf.to_vec();
    let num_tables = u16::from_be_bytes([out[4], out[5]]) as usize;
    for i in 0..num_tables {
        let rec = 12 + i * 16;
        if &out[rec..rec + 4] == b"OS/2" {
            let off = u32::from_be_bytes([out[rec + 8], out[rec + 9], out[rec + 10], out[rec + 11]])
                as usize;
            out[off..off + 2].copy_from_slice(&version.to_be_bytes());
            out[off + 8..off + 10].copy_from_slice(&fs_type.to_be_bytes());
            if let Some(new_len) = override_len {
                out[rec + 12..rec + 16].copy_from_slice(&new_len.to_be_bytes());
            }
            return out;
        }
    }
    panic!("base TTF missing OS/2 table");
}

#[test]
fn os2_embed_policy_matrix_and_ttc_most_restrictive() {
    use quire_core::typeset::{Os2EmbedPolicy, font_file_embed_policy};

    let Some(base_ttf) = common::load_test_font_bytes() else {
        return;
    };

    // Total ordering invariant across OpenType OS/2 embedding tiers.
    assert!(Os2EmbedPolicy::Installable < Os2EmbedPolicy::Editable);
    assert!(Os2EmbedPolicy::Editable < Os2EmbedPolicy::PreviewAndPrint);
    assert!(Os2EmbedPolicy::PreviewAndPrint < Os2EmbedPolicy::Restricted);

    // Individual flags (OS/2 v4).
    let installable = patch_real_ttf_os2(&base_ttf, 4, 0x0000, None);
    let editable = patch_real_ttf_os2(&base_ttf, 4, 0x0008, None);
    let preview = patch_real_ttf_os2(&base_ttf, 4, 0x0004, None);
    let restricted = patch_real_ttf_os2(&base_ttf, 4, 0x0002, None);

    assert_eq!(
        font_file_embed_policy(&installable),
        Os2EmbedPolicy::Installable
    );
    assert_eq!(font_file_embed_policy(&editable), Os2EmbedPolicy::Editable);
    assert_eq!(
        font_file_embed_policy(&preview),
        Os2EmbedPolicy::PreviewAndPrint
    );
    assert_eq!(
        font_file_embed_policy(&restricted),
        Os2EmbedPolicy::Restricted
    );

    // Bit 9 (`0x0200` bitmap-only) -> Restricted even if low bits are 0.
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 4, 0x0200, None)),
        Os2EmbedPolicy::Restricted
    );
    // Bit 8 (`0x0100` no subsetting) does NOT restrict embeddability.
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 4, 0x0100, None)),
        Os2EmbedPolicy::Installable
    );
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 4, 0x0108, None)),
        Os2EmbedPolicy::Editable
    );
    // OS/2 v2 vs v3+ with combined bits `0x000C` (PreviewAndPrint + Editable).
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 2, 0x000C, None)),
        Os2EmbedPolicy::Editable
    );
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 3, 0x000C, None)),
        Os2EmbedPolicy::Restricted
    );
    // Truncated OS/2 table fails closed to Restricted.
    assert_eq!(
        font_file_embed_policy(&patch_real_ttf_os2(&base_ttf, 4, 0x0000, Some(6))),
        Os2EmbedPolicy::Restricted
    );
    // Multi-face `.ttc` collection: most restrictive face wins!
    let ttc_mixed = build_two_face_ttc(&installable, &preview);
    assert_eq!(
        font_file_embed_policy(&ttc_mixed),
        Os2EmbedPolicy::PreviewAndPrint
    );
    let ttc_locked = build_two_face_ttc(&editable, &restricted);
    assert_eq!(
        font_file_embed_policy(&ttc_locked),
        Os2EmbedPolicy::Restricted
    );
}

#[test]
fn typst_bundle_policy_separation_and_isolated_compile_parity() {
    use std::collections::HashMap;
    use std::io::Read;

    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::diagnostics::{TypstFontSkipReason, WarningDetail};
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::session::TypographyPatch;
    use quire_core::typeset::{FontRegistry, compile_typst_source_with_files};

    let Some(base_ttf) = common::load_test_font_bytes() else {
        return;
    };
    let editable_sys_ttf = synthesize_test_system_font(&base_ttf, "EditSystem Serif", Some(0x0008));
    let preview_sys_ttf = synthesize_test_system_font(&base_ttf, "PrevSystem Serif", Some(0x0004));
    let preview_user_ttf = synthesize_test_system_font(&base_ttf, "PrevCustom Serif", Some(0x0004));

    let mut img = image::RgbImage::new(64, 48);
    for p in img.pixels_mut() {
        *p = image::Rgb([40, 90, 140]);
    }
    let mut png_cur = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut png_cur, image::ImageFormat::Png)
        .unwrap();
    let png_bytes = png_cur.into_inner();

    let mut assets = AssetStore::default();
    let img_id = assets.insert("plate.png", "image/png", png_bytes);

    let work = Work {
        metadata: WorkMetadata {
            title: "Typst Source Bundle Proof".into(),
            authors: vec!["Gutenberg Press".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part I: Typography".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks: vec![
                        Block::paragraph(vec![Inline::Text(
                            "Opening prose to test exact page parity between session compile and isolated Typst source bundle.".repeat(12),
                        )]),
                        Block::Image {
                            asset_id: img_id,
                            alt: "Test Plate".into(),
                            caption: Some("Plate I: Specimen".into()),
                        },
                        Block::paragraph(vec![Inline::Text(
                            "Closing paragraph after illustration.".into(),
                        )]),
                    ],
                    children: Vec::new(),
                }],
            },
        ],
        assets,
        ..Default::default()
    };

    let seed_archive = export_project_archive(&Project::from_work(work)).unwrap();

    let mut shared = FontRegistry::new();
    assert!(shared.add_font_bytes(base_ttf.clone()) > 0);
    assert!(shared.add_system_font_bytes("EditSystem-Regular.ttf", editable_sys_ttf.clone()) > 0);
    assert!(shared.add_system_font_bytes("PrevSystem-Regular.ttf", preview_sys_ttf.clone()) > 0);

    let mut session = QuireSession::new();
    session.add_shared_fonts(&shared);
    session.add_user_font_bytes("PrevCustom-Regular.ttf", preview_user_ttf.clone());
    session.load_project_archive(&seed_archive).unwrap();

    // 1. Embedding policy separation between `.quire` archives and Typst source bundles:
    //    - PreviewAndPrint user font: `.quire` embeds unconditionally, Typst `.zip` skips (`LicenseNotEditable`).
    session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PrevCustom Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let quire_user = session.export_project_archive_with_report().unwrap();
    assert_eq!(
        import_project_archive(&quire_user.bytes)
            .unwrap()
            .custom_fonts
            .items
            .len(),
        1,
        ".quire must embed user_fonts unconditionally"
    );
    let CoreOutput::ManuscriptExported {
        bytes: typst_user_zip,
        structured_warnings: typst_user_warns,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::TypstBundle,
        )))
        .expect("export typst bundle")
    else {
        panic!("expected ManuscriptExported");
    };
    assert!(
        typst_user_warns.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::TypstBundleFontSkipped {
                family,
                reason: TypstFontSkipReason::LicenseNotEditable,
            }) if family == "PrevCustom Serif"
        )),
        "Typst bundle must enforce <= Editable on user fonts: {typst_user_warns:?}"
    );
    {
        let za = zip::ZipArchive::new(Cursor::new(&typst_user_zip)).unwrap();
        assert!(
            !(0..za.len()).any(|i| {
                za.name_for_index(i)
                    .is_some_and(|n| n.as_deref().is_ok_and(|s| s.contains("PrevCustom")))
            }),
            "PreviewAndPrint user font must NOT be packaged into Typst bundle"
        );
    }

    //    - PreviewAndPrint OS system font: `.quire` embeds (`<= PreviewAndPrint`), Typst `.zip` skips (`<= Editable`).
    session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("PrevSystem Serif".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let quire_prev_sys = session.export_project_archive_with_report().unwrap();
    assert_eq!(
        import_project_archive(&quire_prev_sys.bytes)
            .unwrap()
            .custom_fonts
            .items
            .len(),
        1,
        ".quire must embed PreviewAndPrint OS system font"
    );
    let CoreOutput::ManuscriptExported {
        structured_warnings: typst_prev_warns,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::TypstBundle,
        )))
        .unwrap()
    else {
        panic!("expected ManuscriptExported");
    };
    assert!(typst_prev_warns.iter().any(|w| matches!(
        &w.detail,
        Some(WarningDetail::TypstBundleFontSkipped {
            family,
            reason: TypstFontSkipReason::LicenseNotEditable,
        }) if family == "PrevSystem Serif"
    )));

    //    - Editable OS system font (`0x0008`):
    //      * With `include_system_fonts: false`, Typst `.zip` skips with `SystemFontsExcluded`.
    //      * With `include_system_fonts: true`, Typst `.zip` bundles it + Liberation Serif + LICENSE,
    //        AND compiles in a completely fresh isolated `FontRegistry` with 0 unknown-font warnings
    //        AND exact page-count parity with `session.compile_and_inspect(1)`!
    session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("EditSystem Serif".into()),
                chapter_heading_font: Some(Some("Liberation Serif".into())),
                ..Default::default()
            },
        )
        .unwrap();

    let mut no_sys_args = ExportManuscriptArgs::new(ExportManuscriptFormat::TypstBundle);
    no_sys_args.include_system_fonts = false;
    let CoreOutput::ManuscriptExported {
        structured_warnings: no_sys_warns,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(no_sys_args))
        .unwrap()
    else {
        panic!("expected ManuscriptExported");
    };
    assert!(no_sys_warns.iter().any(|w| matches!(
        &w.detail,
        Some(WarningDetail::TypstBundleFontSkipped {
            family,
            reason: TypstFontSkipReason::SystemFontsExcluded,
        }) if family == "EditSystem Serif"
    )));

    // Baseline compiled page count from live session.
    let live_compiled = session.compile_and_inspect(1).expect("compile session");
    let expected_pages = live_compiled.total_pages;
    assert!(expected_pages > 0);

    // Export full self-contained Typst `.zip`.
    let CoreOutput::ManuscriptExported {
        bytes: bundle_zip,
        filename_ext,
        mime_type,
        structured_warnings: bundle_warns,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::TypstBundle,
        )))
        .expect("export full typst bundle")
    else {
        panic!("expected ManuscriptExported");
    };
    assert_eq!(filename_ext, "zip");
    assert_eq!(mime_type, "application/zip");
    assert!(
        bundle_warns.is_empty(),
        "expected clean Typst bundle export warnings, got: {bundle_warns:?}"
    );

    // Unzip everything in memory and construct a brand-new EMPTY FontRegistry from `fonts/*` ONLY.
    let mut za = zip::ZipArchive::new(Cursor::new(&bundle_zip)).expect("open typst zip");
    let mut main_typ = String::new();
    let mut readme_txt = String::new();
    let mut has_liberation_license = false;
    let mut extracted_files: HashMap<String, Vec<u8>> = HashMap::new();
    let mut isolated_fonts = FontRegistry::new();

    for i in 0..za.len() {
        let mut entry = za.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        if name == "main.typ" {
            main_typ = String::from_utf8(data).unwrap();
        } else if name == "README.txt" {
            readme_txt = String::from_utf8(data).unwrap();
        } else if name == "fonts/LICENSE-Liberation.txt" {
            let lic = String::from_utf8(data).unwrap();
            assert!(lic.contains("SIL OPEN FONT LICENSE"));
            has_liberation_license = true;
        } else if name.starts_with("fonts/") {
            assert!(
                isolated_fonts.add_font_bytes(data) > 0,
                "failed to load bundled font {name}"
            );
        } else if name.starts_with("assets/") {
            extracted_files.insert(name, data);
        }
    }

    assert!(!main_typ.is_empty(), "main.typ missing");
    assert!(
        !main_typ.contains("\"/assets/"),
        "main.typ must use relative assets/ paths, not absolute /assets/"
    );
    assert!(
        readme_txt.contains("Typst version: 0.15.1"),
        "README.txt must pin Typst 0.15.1: {readme_txt}"
    );
    assert!(
        has_liberation_license,
        "fonts/LICENSE-Liberation.txt must be bundled when Liberation Serif is included"
    );
    assert!(
        !extracted_files.is_empty(),
        "prepared print assets must be bundled under assets/"
    );

    // Compile `main.typ` strictly against `isolated_fonts` + `extracted_files`!
    let (bundle_doc, compile_warns) =
        compile_typst_source_with_files(main_typ, &isolated_fonts, extracted_files)
            .expect("isolated Typst bundle must compile cleanly");
    assert!(
        !compile_warns
            .iter()
            .any(|w| w.to_ascii_lowercase().contains("unknown font family")),
        "isolated Typst bundle must have 0 unknown-font-family warnings: {compile_warns:?}"
    );
    assert_eq!(
        bundle_doc.pages().len(),
        expected_pages,
        "isolated Typst bundle page count must match session Reading PDF exactly"
    );
}

#[test]
fn work_validate_and_archive_reject_tree_exceeding_max_depth() {
    use quire_core::model::{LiteraryNode, MAX_TREE_DEPTH, NodeId, NodeKind, Project, Work};

    let mut node = LiteraryNode {
        id: NodeId(17),
        kind: NodeKind::Chapter,
        title: "Too Deep".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text("Prose".into())])],
        children: Vec::new(),
    };
    for id in (1..=16u32).rev() {
        node = LiteraryNode {
            id: NodeId(id),
            kind: NodeKind::Part,
            title: format!("Level {id}"),
            blocks: Vec::new(),
            children: vec![node],
        };
    }
    let mut work = Work::default();
    work.tree.push(node);
    work.next_node_id = Some(18);

    assert!(
        work.validate().is_err(),
        "tree of depth {} (> MAX_TREE_DEPTH={}) must fail Work::validate()",
        17,
        MAX_TREE_DEPTH
    );
    let project = Project::from_work(work);
    assert!(
        project.validate().is_err(),
        "Project::validate must reject tree deeper than MAX_TREE_DEPTH"
    );
    assert!(
        export_project_archive(&project).is_err(),
        "export_project_archive must reject tree deeper than MAX_TREE_DEPTH"
    );
}

#[test]
fn typst_bundle_preserves_literal_assets_prose_surfaces_bad_assets_and_lists_missing_fonts() {
    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::diagnostics::WarningDetail;
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::model::{
        AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Project, Work,
    };
    use std::io::Read;

    let mut png = Vec::new();
    image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([10, 20, 30])))
        .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("encode png");

    let mut work = Work::default();
    work.metadata.title = "Typst Edge Bundle".into();
    work.assets.insert("good-img", "image/png", png);
    work.assets
        .insert("corrupt-img", "image/png", b"not valid png bytes".to_vec());

    let ch = LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Chapter One".into(),
        blocks: vec![
            Block::paragraph(vec![Inline::Text(
                "Literal path \"/assets/a0001.png\" must never be rewritten in prose.".into(),
            )]),
            Block::Image {
                asset_id: AssetId("good-img".into()),
                alt: "Good".into(),
                caption: None,
            },
            Block::Image {
                asset_id: AssetId("corrupt-img".into()),
                alt: "Corrupt".into(),
                caption: None,
            },
        ],
        children: Vec::new(),
    };
    work.tree.push(ch);
    work.next_node_id = Some(2);

    let mut session = QuireSession::new();
    let seed = export_project_archive(&Project::from_work(work)).expect("seed archive");
    session.load_project_archive(&seed).expect("load archive");
    session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("Unloaded Missing Serif".into()),
                ..Default::default()
            },
        )
        .expect("set typography");

    let CoreOutput::ManuscriptExported {
        bytes,
        structured_warnings,
        ..
    } = session
        .execute(CoreCommand::ExportManuscript(ExportManuscriptArgs::new(
            ExportManuscriptFormat::TypstBundle,
        )))
        .expect("export typst bundle")
    else {
        panic!("expected ManuscriptExported");
    };

    // Corrupt image must surface UnreadableImage instead of silently discarding bad_assets.
    assert!(
        structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::UnreadableImage { asset_id, .. }) if asset_id == "corrupt-img"
        )),
        "expected UnreadableImage warning for corrupt-img: {structured_warnings:?}"
    );

    let mut za = zip::ZipArchive::new(Cursor::new(&bytes)).expect("open zip");
    let mut main_typ = String::new();
    za.by_name("main.typ")
        .expect("main.typ")
        .read_to_string(&mut main_typ)
        .unwrap();
    let mut readme = String::new();
    za.by_name("README.txt")
        .expect("README.txt")
        .read_to_string(&mut readme)
        .unwrap();

    // Literal prose containing `"/assets/a0001.png"` must stay intact while real image uses `assets/a0001.png`.
    assert!(
        main_typ
            .contains(r#"Literal path \"/assets/a0001.png\" must never be rewritten in prose."#),
        "literal prose path must not be corrupted by global replace:\n{main_typ}"
    );
    assert!(
        main_typ.contains("#image(\"assets/a0001.png\""),
        "prepared image must be emitted directly with relative assets/ prefix:\n{main_typ}"
    );

    // Referenced-but-not-loaded font family must be listed explicitly in README.txt.
    assert!(
        readme.contains("Unloaded Missing Serif (not loaded in session)"),
        "README.txt must list referenced-but-not-loaded font families:\n{readme}"
    );
}

#[test]
fn typst_bundle_version_pin_matches_workspace_cargo_lock() {
    use quire_core::export::typst_bundle::PINNED_TYPST_VERSION;

    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("read workspace Cargo.lock");
    let mut lines = lock.lines();
    let mut lock_version: Option<String> = None;
    while let Some(line) = lines.next() {
        if line.trim() == "name = \"typst\""
            && let Some(ver_line) = lines.next()
            && let Some(rest) = ver_line.trim().strip_prefix("version = \"")
            && let Some(ver) = rest.strip_suffix('"')
        {
            lock_version = Some(ver.to_string());
            break;
        }
    }
    let lock_version = lock_version.expect("locate typst package version in Cargo.lock");
    assert_eq!(
        PINNED_TYPST_VERSION, lock_version,
        "PINNED_TYPST_VERSION in typst_bundle.rs drifted from Cargo.lock typst crate version"
    );
}

#[test]
fn ttc_font_bombs_are_rejected_without_panic_or_session_loss() {
    use quire_core::typeset::{FontRegistry, validate_font_container_bytes};

    // (a) 12-byte header-only .ttc with numFonts = 0xFFFFFFFF
    let header_bomb = b"ttcf\x00\x01\x00\x00\xff\xff\xff\xff".to_vec();
    assert!(validate_font_container_bytes(&header_bomb).is_err());
    let mut reg = FontRegistry::new();
    assert_eq!(reg.add_font_bytes(header_bomb.clone()), 0);
    assert!(quire_core::typeset::font_family_names(&header_bomb).is_empty());

    // (b) Duplicate-offset .ttc (both <= MAX_TTC_FACES and 100k entries)
    let Some(base_ttf) = common::load_test_font_bytes() else {
        return;
    };
    let make_dup_ttc = |n: u32| -> Vec<u8> {
        let base = ((12 + 4 * n as usize) + 3) & !3;
        let mut t = base_ttf.clone();
        let num_tables = u16::from_be_bytes([t[4], t[5]]) as usize;
        for i in 0..num_tables {
            let o = 12 + 16 * i;
            let old = u32::from_be_bytes([t[o + 8], t[o + 9], t[o + 10], t[o + 11]]);
            t[o + 8..o + 12].copy_from_slice(&(old + base as u32).to_be_bytes());
        }
        let mut out = Vec::with_capacity(base + t.len());
        out.extend_from_slice(b"ttcf\x00\x01\x00\x00");
        out.extend_from_slice(&n.to_be_bytes());
        for _ in 0..n {
            out.extend_from_slice(&(base as u32).to_be_bytes());
        }
        out.resize(base, 0);
        out.extend_from_slice(&t);
        out
    };
    let dup2 = make_dup_ttc(2);
    assert!(
        validate_font_container_bytes(&dup2)
            .unwrap_err()
            .to_string()
            .contains("duplicate"),
        "duplicate face offsets must be rejected even when numFonts <= MAX_TTC_FACES"
    );
    let dup100k = make_dup_ttc(100_000);
    assert!(
        validate_font_container_bytes(&dup100k)
            .unwrap_err()
            .to_string()
            .contains("exceeding the limit")
    );
    assert_eq!(reg.add_font_bytes(dup100k), 0);

    // (c) Corrupted .quire archive whose custom_fonts entry is the 12-byte .ttc bomb must
    // fail cleanly in load_project_archive without clearing the already-open project.
    use quire_core::importer::MarkdownImporter;
    let mut s = QuireSession::new();
    s.add_user_font_bytes("Good.ttf", base_ttf.clone());
    s.import_source(&MarkdownImporter, b"# One\n\nHello.\n")
        .unwrap();
    let fams = s.font_families();
    let target_fam = fams
        .first()
        .cloned()
        .unwrap_or_else(|| "Liberation Serif".into());
    s.set_typography(
        1,
        TypographyPatch {
            font_family: Some(target_fam),
            ..Default::default()
        },
    )
    .unwrap();
    let good = s.export_project_archive().unwrap();
    let mut zi = zip::ZipArchive::new(std::io::Cursor::new(&good)).unwrap();
    let mut evil_buf = Vec::new();
    {
        let mut zo = zip::ZipWriter::new(std::io::Cursor::new(&mut evil_buf));
        let opts = zip::write::SimpleFileOptions::default();
        for i in 0..zi.len() {
            let mut f = zi.by_index(i).unwrap();
            let name = f.name().unwrap().into_owned();
            let mut data = Vec::new();
            std::io::Read::read_to_end(&mut f, &mut data).unwrap();
            zo.start_file(&name, opts).unwrap();
            if name.starts_with("custom_fonts/") {
                std::io::Write::write_all(&mut zo, &header_bomb).unwrap();
            } else {
                std::io::Write::write_all(&mut zo, &data).unwrap();
            }
        }
        zo.finish().unwrap();
    }

    let mut receiver = QuireSession::new();
    receiver
        .import_source(&MarkdownImporter, b"# Unsaved work\n\nText.\n")
        .unwrap();
    let err = receiver
        .load_project_archive(&evil_buf)
        .expect_err("corrupt .ttc in archive custom_fonts must fail cleanly");
    assert_eq!(err.code(), ErrorCode::ArchiveFailed);
    let intact = receiver.inspect_structure(0, 10).unwrap();
    assert_eq!(intact.tree[0].title, "Unsaved work");
}

#[test]
fn remove_custom_asset_keeps_referenced_ornament_pinned_and_archive_valid() {
    use quire_core::importer::MarkdownImporter;
    let mut session = QuireSession::new();
    if let Some(fb) = common::load_test_font_bytes() {
        session.add_font_bytes(fb);
    }
    session
        .import_source(&MarkdownImporter, b"# One\n\nHello.\n\n# Two\n\nWorld.\n")
        .unwrap();
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 8"><rect width="24" height="8"/></svg>"#;
    session
        .add_custom_asset("fleuron", "image/svg+xml", svg.to_vec())
        .unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_heading_ornament_asset: Some(Some(AssetId("fleuron".into()))),
                ..Default::default()
            },
        )
        .unwrap();

    // Removing a still-referenced custom asset must keep its bytes pinned in the open project.
    assert!(
        !session.remove_custom_asset(&AssetId("fleuron".into())),
        "referenced ornament must stay pinned in project.custom_assets"
    );
    let saved = session.export_project_archive().unwrap();
    let mut reopened = QuireSession::new();
    reopened
        .load_project_archive(&saved)
        .expect("saved archive with pinned ornament must reopen cleanly");

    // After unlinking from layout, the undo snapshot still references `fleuron`, so removal keeps
    // its bytes pinned and undoing the unlink still exports a valid reloadable archive.
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_heading_ornament_asset: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        !session.remove_custom_asset(&AssetId("fleuron".into())),
        "ornament referenced in undo history must remain pinned until history no longer references it"
    );
    session.undo().unwrap();
    let saved_after_undo = session.export_project_archive().unwrap();
    reopened
        .load_project_archive(&saved_after_undo)
        .expect("saved archive after undo must reopen cleanly");

    // An asset never referenced by live state or undo/redo history is evicted normally.
    session
        .add_custom_asset("unused-fleuron", "image/svg+xml", svg.to_vec())
        .unwrap();
    assert!(session.remove_custom_asset(&AssetId("unused-fleuron".into())));
}

#[test]
fn part_intro_prose_emits_divider_once_before_intro_and_mislabeled_png_compiles() {
    use quire_core::importer::MarkdownImporter;
    use quire_core::typeset::generate_typst_source;

    let src = "---\ntitle: Parts Book\nquire_structure: parts\n---\n\n# Part One\n\nINTROPROSE for part one.\n\n## Chapter 1\n\nBody 1.\n\n# Part Two\n\n## Chapter 2\n\nBody 2.\n";
    let mut sess = QuireSession::new();
    if let Some(fb) = common::load_test_font_bytes() {
        sess.add_font_bytes(fb);
    }
    sess.import_source(&MarkdownImporter, src.as_bytes())
        .unwrap();
    let proj = sess.project().unwrap();
    let work = proj.work().unwrap();
    let book = &proj.volumes[0];
    let node_map = work.node_map();
    let expanded = Work::expand_node_ids_with_map(&book.node_ids, &node_map).unwrap();
    let nodes: Vec<&LiteraryNode> = expanded
        .iter()
        .filter_map(|id| node_map.get(id).copied())
        .collect();
    let typ = generate_typst_source(
        work,
        book,
        &nodes,
        &std::collections::HashMap::new(),
        &proj.image_overrides,
    );

    // `Part One` divider must appear ONCE, strictly BEFORE `INTROPROSE`, and never
    // be repeated as a chapter heading or second divider before `Chapter 1`.
    let part_divider_tag = "#heading(level: 1)[#\"Part One\";] <quire-part-heading>";
    let part_divider_positions: Vec<_> = typ.match_indices(part_divider_tag).collect();
    assert_eq!(
        part_divider_positions.len(),
        1,
        "Part One divider must appear exactly once:\n{typ}"
    );
    let intro_pos = typ.find("INTROPROSE for part one.").expect("intro prose");
    assert!(
        part_divider_positions[0].0 < intro_pos,
        "Part One divider must precede its intro prose:\n{typ}"
    );
    assert!(
        !typ.contains("[#\"Part One\";] <quire-chapter-heading"),
        "Part One intro prose must not print a duplicate chapter heading:\n{typ}"
    );

    // PNG bytes labeled as image/jpeg canonicalize to image/png and compile cleanly.
    const PNG_1X1: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    let mut assets = quire_core::model::AssetStore::default();
    let aid = assets.insert_with_dims(
        "img-1",
        "image/jpeg",
        PNG_1X1.to_vec(),
        Ok(quire_core::images::ImageIntrinsicDims::Raster {
            width_px: 1,
            height_px: 1,
        }),
    );
    assert_eq!(assets.get(&aid).unwrap().mime, "image/png");
    let work_img = Work {
        metadata: WorkMetadata {
            title: "Mislabeled Image".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chap".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Before.".into())]),
                Block::Image {
                    asset_id: aid,
                    alt: "x".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("After.".into())]),
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    if let Some(mut img_sess) = common::make_session(work_img, true) {
        let diag = img_sess
            .compile_and_inspect(1)
            .expect("mislabeled PNG-as-JPEG must compile cleanly");
        assert!(diag.total_pages >= 1);
    }
}

#[test]
fn typst_bundle_includes_fallback_script_fonts_and_matching_licenses() {
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::importer::MarkdownImporter;
    use std::io::Read as _;

    let Some(base_ttf) = common::load_test_font_bytes() else {
        return;
    };
    let mut sess = QuireSession::new();
    sess.add_font_bytes(base_ttf);
    let dejavu_path = "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf";
    if let Ok(bytes) = std::fs::read(dejavu_path) {
        sess.add_system_font_bytes("DejaVuSerif.ttf", bytes);
    }
    let arabic_path = "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf";
    let has_arabic_sys = if let Ok(bytes) = std::fs::read(arabic_path) {
        sess.add_system_font_bytes("NotoNaskhArabic-Regular.ttf", bytes) > 0
    } else {
        false
    };
    let md = "---\ntitle: Mixed\nlang: en\n---\n\n# One\n\nEnglish prose.\n\n# Two\n\nهذا نص عربي للاختبار.\n";
    sess.import_source(&MarkdownImporter, md.as_bytes())
        .unwrap();
    let exported = sess
        .export_manuscript(&ExportManuscriptArgs::new(
            ExportManuscriptFormat::TypstBundle,
        ))
        .expect("export typst bundle");
    let mut za = zip::ZipArchive::new(std::io::Cursor::new(&exported.bytes)).unwrap();
    let names: Vec<String> = (0..za.len())
        .map(|i| za.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    let mut readme = String::new();
    za.by_name("README.txt")
        .unwrap()
        .read_to_string(&mut readme)
        .unwrap();
    assert!(
        names.iter().any(|n| n == "fonts/LICENSE-Liberation.txt"),
        "expected LICENSE-Liberation.txt: {names:?}"
    );
    if std::path::Path::new(dejavu_path).exists() {
        assert!(
            names.iter().any(|n| n == "fonts/LICENSE-DejaVu.txt"),
            "expected LICENSE-DejaVu.txt when DejaVu bundled: {names:?}"
        );
        assert!(readme.contains("LICENSE-DejaVu.txt"), "{readme}");
    }
    if has_arabic_sys {
        assert!(
            names.iter().any(|n| n.contains("NotoNaskhArabic")),
            "expected NotoNaskhArabic fallback font bundled for Arabic chapter in en book: {names:?}"
        );
        assert!(
            names.iter().any(|n| n == "fonts/LICENSE-Noto.txt"),
            "expected LICENSE-Noto.txt when Noto bundled: {names:?}"
        );
        assert!(readme.contains("LICENSE-Noto.txt"), "{readme}");
    }
}

#[test]
fn legacy_text_only_pdf_archive_carries_damage_into_imposition_and_dedupes_mixed_sizes_by_code() {
    use std::io::{Cursor, Read, Write};

    use quire_core::diagnostics::WarningCode;

    let rewrite_manifest = |zip_bytes: &[u8], edit: &dyn Fn(&mut serde_json::Value)| -> Vec<u8> {
        let mut src = zip::ZipArchive::new(Cursor::new(zip_bytes)).unwrap();
        let mut manifest: serde_json::Value =
            serde_json::from_reader(src.by_name("project.json").unwrap()).unwrap();
        edit(&mut manifest);
        let new_manifest = serde_json::to_vec(&manifest).unwrap();
        let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..src.len() {
            let mut entry = src.by_index(i).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            if name == "project.json" {
                bytes = new_manifest.clone();
            }
            out.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            out.write_all(&bytes).unwrap();
        }
        out.finish().unwrap().into_inner()
    };

    let make_pdf_with_boxes = |boxes: &[(f64, f64)]| -> Vec<u8> {
        use lopdf::{Dictionary, Document, Object, Stream};

        let mut doc = Document::with_version("1.5");
        let pages_id = doc.new_object_id();
        let mut kids = Vec::new();
        for &(w, h) in boxes {
            let content_id = doc.add_object(Stream::new(Dictionary::new(), b"q Q".to_vec()));
            let mut page = Dictionary::new();
            page.set("Type", Object::Name(b"Page".to_vec()));
            page.set("Parent", Object::Reference(pages_id));
            page.set(
                "MediaBox",
                Object::Array(vec![
                    0.into(),
                    0.into(),
                    (w as f32).into(),
                    (h as f32).into(),
                ]),
            );
            page.set("Contents", Object::Reference(content_id));
            let pid = doc.add_object(Object::Dictionary(page));
            kids.push(Object::Reference(pid));
        }
        let mut pages = Dictionary::new();
        pages.set("Type", Object::Name(b"Pages".to_vec()));
        pages.set("Count", Object::Integer(kids.len() as i64));
        pages.set("Kids", Object::Array(kids));
        doc.objects.insert(pages_id, Object::Dictionary(pages));
        let mut catalog = Dictionary::new();
        catalog.set("Type", Object::Name(b"Catalog".to_vec()));
        catalog.set("Pages", Object::Reference(pages_id));
        let catalog_id = doc.add_object(Object::Dictionary(catalog));
        doc.trailer.set("Root", Object::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    };

    // 1. Legacy text-only damaged-source notice on an already-repaired PDF archive receives
    //    WarningCode::SourcePdfDamaged at load time and is carried into impose_volume.
    let intact_pdf = make_pdf_with_boxes(&[(420.0, 595.0), (420.0, 595.0)]);
    let mut seed_sess = QuireSession::new();
    seed_sess
        .import_pdf(Some("repaired.pdf"), intact_pdf)
        .expect("import intact pdf");
    let base_archive = seed_sess.export_project_archive().expect("export archive");
    let legacy_damaged_msg = "source PDF appears damaged or truncated: missing %%EOF marker and 1 page(s) reference missing content objects (those pages will render blank)";
    let legacy_damaged_archive = rewrite_manifest(&base_archive, &|m| {
        m["work"]["import_warnings"] = serde_json::json!([legacy_damaged_msg]);
        m["work"]
            .as_object_mut()
            .unwrap()
            .remove("structured_import_warnings");
    });

    let mut reopen_damaged = QuireSession::new();
    let report = reopen_damaged
        .load_project_archive(&legacy_damaged_archive)
        .expect("load legacy damaged PDF archive");
    assert_eq!(
        report
            .structured_import_warnings
            .iter()
            .filter(|w| w.code == WarningCode::SourcePdfDamaged)
            .count(),
        1,
        "legacy damaged warning must load as SourcePdfDamaged: {:?}",
        report.structured_import_warnings
    );
    let imposed = reopen_damaged
        .impose_volume(1)
        .expect("impose reopened PDF");
    assert!(
        imposed
            .structured_warnings
            .iter()
            .any(|w| w.code == WarningCode::SourcePdfDamaged && w.message == legacy_damaged_msg),
        "impose_volume must carry legacy damaged-source notice: {:?}",
        imposed.structured_warnings
    );

    // 2. Legacy text-only mixed-page-size warning with outdated rounding text must deduplicate
    //    against fresh inspect_pdf output by WarningCode rather than message text.
    let mixed_pdf = make_pdf_with_boxes(&[(420.0, 595.0), (595.0, 842.0)]);
    let mut mixed_seed = QuireSession::new();
    mixed_seed
        .import_pdf(Some("mixed.pdf"), mixed_pdf)
        .expect("import mixed pdf");
    let mixed_archive = mixed_seed.export_project_archive().expect("export mixed");
    let legacy_mixed_archive = rewrite_manifest(&mixed_archive, &|m| {
        m["work"]["import_warnings"] = serde_json::json!([
            "source PDF contains mixed page sizes (148.0-210.0 x 210.0-297.0 mm); legacy wording"
        ]);
        m["work"]
            .as_object_mut()
            .unwrap()
            .remove("structured_import_warnings");
    });
    let mut reopen_mixed = QuireSession::new();
    let mixed_report = reopen_mixed
        .load_project_archive(&legacy_mixed_archive)
        .expect("load legacy mixed PDF archive");
    let mixed_count = mixed_report
        .structured_import_warnings
        .iter()
        .filter(|w| w.code == WarningCode::MixedPageSizes)
        .count();
    assert_eq!(
        mixed_count, 1,
        "reopen must deduplicate legacy MixedPageSizes by code: {:?}",
        mixed_report.structured_import_warnings
    );
    assert_eq!(
        mixed_report.structured_import_warnings.len(),
        1,
        "legacy MixedPageSizes must not linger as an extra General warning: {:?}",
        mixed_report.structured_import_warnings
    );
}

#[test]
fn archive_roundtrip_keeps_deliberate_exclusions_and_a_reopened_split_inherits_the_node_kind() {
    use quire_core::diagnostics::WarningDetail;

    let work = Work {
        metadata: WorkMetadata {
            title: "Archive Structural Metadata".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening chapter prose.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "Afterword".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Closing notes.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Chapter,
                title: "Deleted Bonus".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Deliberately omitted chapter.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };

    let mut sess = common::make_session(work, false).unwrap();
    sess.update_node(NodeId(3), None, None, Some(true))
        .expect("deliberately exclude chapter 3");
    sess.merge_literary_with_previous(NodeId(2))
        .expect("merge BackMatter into Chapter One");

    let saved = sess.export_project_archive().expect("save archive");

    let mut reopened = QuireSession::new();
    let report = reopened
        .load_project_archive(&saved)
        .expect("reload archive");
    assert!(
        !report
            .structured_warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::UnassignedChapters { .. }))),
        "reopened deliberately excluded chapter must not warn as unassigned: {:?}",
        report.structured_warnings
    );

    let split_rep = reopened
        .split_literary_at(&[SplitPoint::title(NodeId(1), 1)], None)
        .expect("split merged BackMatter heading after archive reopen");
    assert_eq!(split_rep.chapters[1].title, "Afterword");
    let created = reopened
        .project()
        .unwrap()
        .work()
        .unwrap()
        .find_node(split_rep.created_node_ids[0])
        .expect("restored node");
    assert_eq!(
        created.kind,
        NodeKind::Chapter,
        "a split after reopening is a new edit and takes the split chapter's kind"
    );
}

#[test]
fn a_new_book_flips_on_the_long_edge_and_an_archive_keeps_its_stored_flip_edge() {
    use quire_core::model::FlipEdge;

    let project = Project::from_work(portable_make_work());
    assert_eq!(project.volumes[0].imposition.flip_edge, FlipEdge::LongEdge);

    // A book saved with the old default keeps it: the stored value wins over the new default.
    let mut short = project;
    short.volumes[0].imposition.flip_edge = FlipEdge::ShortEdge;
    let archive = export_project_archive(&short).unwrap();
    let stored = import_project_archive(&archive).unwrap();
    assert_eq!(stored.volumes[0].imposition.flip_edge, FlipEdge::ShortEdge);

    let mut session = QuireSession::new();
    session.load_project_archive(&archive).unwrap();
    assert_eq!(
        session.get_volume_settings(1).unwrap().imposition.flip_edge,
        FlipEdge::ShortEdge
    );
}
