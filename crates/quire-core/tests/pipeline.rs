use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use image::{ImageBuffer, ImageFormat, Rgb};
use quire_core::archive::{export_project_archive, import_project_archive};
use quire_core::images::{DpiSeverity, inspect_image, prepare_image_for_print};
use quire_core::impose::{
    FlipEdge, ImpositionSpec, generate_calibration_sheet_pdf, impose_folio_pdf,
};
use quire_core::model::{
    Asset, AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterOverride, ChapterStart,
    DEFAULT_PAPER_CALIPER_MM, DropCapStyle, FolioPosition, ImagePlacement, ImageSpec, Inline,
    LayoutSpec, LiteraryNode, NodeId, NodeKind, PhysicalBook, Project, TocConfig, TocStyle, Work,
    WorkMetadata,
};
use quire_core::session::{ImpositionPatch, QuireSession, TocPatch, TypographyPatch};
use quire_core::structure::{auto_split_physical_books, group_literary_nodes};
use quire_core::trace::{TraceBuffer, TraceLevel};
use quire_core::typeset::{FontRegistry, PreviewFormat, compile_book};

fn load_test_font_bytes() -> Option<Vec<u8>> {
    for candidate in [
        "/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
        "/usr/share/fonts/opentype/noto/NotoSerif-Regular.ttf",
        "/System/Library/Fonts/Supplemental/Georgia.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(Path::new(candidate)) {
            return Some(bytes);
        }
    }
    None
}

fn load_test_font() -> Option<FontRegistry> {
    let bytes = load_test_font_bytes()?;
    let mut fonts = FontRegistry::new();
    fonts.add_font_bytes(bytes);
    Some(fonts)
}

#[test]
fn end_to_end_compile_introspect_and_impose_with_woodcut_dropcap_and_blank_versos() {
    let Some(fonts) = load_test_font() else {
        return;
    };

    let sentence = "In the quiet bindery, folded linen signatures awaited the awl, waxed thread, and bone folder. ";
    // Chapter 1: fits on 1 page (page 5, odd) -> forces a BLANK VERSO on page 6 before Chapter 2 on page 7!
    let ch1_blocks: Vec<Block> = (0..5)
        .map(|_| Block::Paragraph(vec![Inline::Text(sentence.repeat(2))]))
        .collect();
    // Chapter 2: multi-page chapter with dialogue lines (testing zero false-positive orphans!).
    let mut ch2_blocks = Vec::new();
    for i in 0..35 {
        if i % 4 == 0 {
            ch2_blocks.push(Block::Paragraph(vec![Inline::Text(
                "“Indeed,” she said.".into(),
            )]));
        } else {
            ch2_blocks.push(Block::Paragraph(vec![Inline::Text(sentence.repeat(2))]));
        }
    }

    let mut extra_assets = AssetStore::default();
    let woodcut_id = extra_assets.insert(
        "woodcut-I",
        "image/svg+xml",
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect x="2" y="2" width="96" height="96" fill="none" stroke="#000" stroke-width="4"/><text x="50" y="72" text-anchor="middle" font-size="64">I</text></svg>"##
            .as_bytes()
            .to_vec(),
    );
    let mut by_letter = BTreeMap::new();
    by_letter.insert('I', woodcut_id);

    let work = Work {
        metadata: WorkMetadata {
            title: "Bindery Spike Test".into(),
            authors: vec!["Quire".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1: First Signature".into(),
                blocks: ch1_blocks,
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2: Second Signature".into(),
                blocks: ch2_blocks,
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
    };

    let layout = LayoutSpec {
        drop_cap: DropCapStyle::WoodcutImages {
            assets_by_letter: by_letter,
            lines: 3,
            gap_mm: 2.0,
        },
        ..LayoutSpec::default()
    };

    let imp_spec = ImpositionSpec {
        creep_mm: 1.0,
        flip_edge: FlipEdge::LongEdge,
        ..ImpositionSpec::default()
    };

    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: Some("Phase 1.5".into()),
        author_line: Some("Quire".into()),
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: TocConfig {
            enabled: true,
            title: "Contents".into(),
            style: TocStyle::Classic,
            depth: 1,
        },
        layout,
        imposition: imp_spec.clone(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };

    let compiled = compile_book(&work, &book, &fonts, &extra_assets, &imp_spec)
        .expect("typst compilation must succeed");

    // Page 1: Title, Page 2: BLANK VERSO, Page 3: TOC, Page 4: BLANK VERSO, Page 5: Ch 1, Page 6: BLANK VERSO, Page 7+: Ch 2!
    assert!(
        compiled.diagnostics.blank_verso_pages.contains(&2)
            && compiled.diagnostics.blank_verso_pages.contains(&4)
            && compiled.diagnostics.blank_verso_pages.contains(&6),
        "expected blank versos 2, 4, 6 to have ZERO header/footer text; got blank_verso_pages={:?}",
        compiled.diagnostics.blank_verso_pages
    );
    assert_eq!(
        compiled.diagnostics.widows_and_orphans.len(),
        0,
        "expected zero false-positive widows/orphans under Typst default protection, got {:?}",
        compiled.diagnostics.widows_and_orphans
    );

    let imposed =
        impose_folio_pdf(&compiled.pdf_bytes, &imp_spec).expect("vector imposition must succeed");
    assert_eq!(imposed.output_pdf_pages, imposed.plan.total_sheets * 2);

    let parsed = lopdf::Document::load_mem(&imposed.pdf_bytes).expect("imposed PDF must load");
    let pages = parsed.get_pages();
    assert_eq!(pages.len(), imposed.output_pdf_pages);
    let first_page_id = *pages.values().next().unwrap();
    let media_box = parsed
        .get_dictionary(first_page_id)
        .unwrap()
        .get(b"MediaBox")
        .unwrap()
        .as_array()
        .unwrap();
    let w = media_box[2].as_float().unwrap();
    let h = media_box[3].as_float().unwrap();
    assert!(
        (w - 841.89).abs() < 0.2,
        "expected A4 landscape width, got {w}"
    );
    assert!(
        (h - 595.28).abs() < 0.2,
        "expected A4 landscape height, got {h}"
    );
}

#[test]
fn chapter_start_modes_and_toc_styles_compile_cleanly() {
    let Some(fonts) = load_test_font() else {
        return;
    };
    let para = Block::Paragraph(vec![Inline::Text(
        "A concise chapter body for testing recto vs next_page vs same_page flow. ".repeat(5),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Flow Modes".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: (1..=4)
            .map(|i| LiteraryNode {
                id: NodeId(i),
                kind: NodeKind::Chapter,
                title: format!("Chapter {i}"),
                blocks: vec![para.clone()],
                children: Vec::new(),
            })
            .collect(),
        assets: AssetStore::default(),
    };

    let mut session = QuireSession::new();
    let font_path = Path::new("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf");
    session.add_font_bytes(std::fs::read(font_path).unwrap());
    let _ = fonts;
    let project = Project::from_work(work);
    let bytes = export_project_archive(&project).unwrap();
    session.load_project_archive(&bytes).unwrap();

    // Recto (default) -> 4 short chapters each forced onto odd pages = 9 pages.
    let d_recto = session.compile_and_inspect(1).unwrap();

    // NextPage + Clean TOC + TopOuter folio + Ornamental heading
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_start: Some(ChapterStart::NextPage),
                chapter_heading_style: Some(ChapterHeadingStyle::Ornamental),
                folio_position: Some(FolioPosition::TopOuter),
                toc: Some(TocPatch {
                    enabled: Some(true),
                    title: Some("Table of Contents".into()),
                    style: Some(TocStyle::Clean),
                    depth: Some(1),
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let d_next = session.compile_and_inspect(1).unwrap();
    assert!(d_next.total_pages < d_recto.total_pages + 2);

    // SamePage + Compact TOC -> all 4 short chapters flow tightly onto fewer pages!
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_start: Some(ChapterStart::SamePage),
                chapter_break_space_mm: Some(10.0),
                include_title_page: Some(false),
                toc: Some(TocPatch {
                    enabled: Some(true),
                    title: None,
                    style: Some(TocStyle::Compact),
                    depth: None,
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let d_same = session.compile_and_inspect(1).unwrap();
    assert!(
        d_same.total_pages < d_recto.total_pages,
        "same_page ({}) should use fewer pages than recto ({})",
        d_same.total_pages,
        d_recto.total_pages
    );
}

#[test]
fn patch_structs_strictly_reject_unknown_fields() {
    let err_toc = serde_json::from_str::<TypographyPatch>(r#"{"toc": true}"#);
    assert!(err_toc.is_err(), "boolean `toc` should be rejected");

    let err_bogus = serde_json::from_str::<TypographyPatch>(r#"{"bogus_key": 1}"#);
    assert!(err_bogus.is_err(), "unknown key must be rejected");

    let err_imp = serde_json::from_str::<ImpositionPatch>(r#"{"unknown_mark": true}"#);
    assert!(err_imp.is_err(), "unknown imposition key must be rejected");

    let err_img = serde_json::from_str::<ImageSpec>(r#"{"bw": true}"#);
    assert!(err_img.is_err(), "unknown image spec key must be rejected");
}

#[test]
fn literary_volume_grouping_and_mid_volume_physical_splitting() {
    let mut nodes = Vec::new();
    let body = "word ".repeat(3500);
    for i in 1..=12u32 {
        nodes.push(LiteraryNode {
            id: NodeId(i),
            kind: NodeKind::Chapter,
            title: format!("Chapter {i}"),
            blocks: vec![Block::Paragraph(vec![Inline::Text(body.clone())])],
            children: Vec::new(),
        });
    }
    let work = Work {
        metadata: WorkMetadata {
            title: "Epic Novel".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: nodes,
        assets: AssetStore::default(),
    };
    let mut project = Project::from_work(work);

    let all_ids: Vec<NodeId> = (1..=12).map(NodeId).collect();
    let vol_id = group_literary_nodes(
        &mut project.work,
        NodeKind::Volume,
        "Volume 1: Clown".into(),
        &all_ids,
    )
    .expect("grouping must succeed");
    assert_eq!(project.work.tree.len(), 1);
    assert_eq!(project.work.tree[0].id, vol_id);
    assert_eq!(project.work.tree[0].children.len(), 12);

    let estimates = auto_split_physical_books(
        &mut project,
        &all_ids,
        40,
        Some("Epic Novel"),
        Some("Volume I — Book {n}"),
        None,
        false,
    )
    .expect("mid-volume split must succeed");

    assert!(estimates.len() >= 2, "expected at least 2 physical books");
    for est in &estimates {
        assert_eq!(est.literary_containers, vec!["Volume 1: Clown"]);
        assert!(est.estimated_spine_mm > 0.0);
    }
    let total_chapters: usize = estimates.iter().map(|e| e.chapter_count).sum();
    assert_eq!(total_chapters, 12);
}

#[test]
fn calibration_sheet_generates_valid_2_page_a4_duplex_pdf() {
    let spec = ImpositionSpec {
        flip_edge: FlipEdge::ShortEdge,
        back_offset_x_mm: 0.5,
        back_offset_y_mm: -0.5,
        ..Default::default()
    };
    let pdf = generate_calibration_sheet_pdf(&spec).expect("calibration sheet must build");
    let doc = lopdf::Document::load_mem(&pdf).expect("calibration PDF must parse");
    assert_eq!(doc.get_pages().len(), 2);
}

#[test]
fn image_dpi_detection_and_grayscale_prep() {
    let img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::from_pixel(200, 100, Rgb([200, 100, 50]));
    let mut png_bytes = Cursor::new(Vec::new());
    img.write_to(&mut png_bytes, ImageFormat::Png).unwrap();
    let asset = Asset {
        mime: "image/png".into(),
        bytes: png_bytes.into_inner(),
    };
    let layout = LayoutSpec::default();
    let spec = ImageSpec {
        placement: ImagePlacement::Inline,
        grayscale: true,
        contrast: 1.2,
        brightness: 0.0,
        width_percent: 85.0,
        cap_to_natural_size: false,
        caption_override: None,
    };

    let diag = inspect_image(&AssetId("fig1".into()), &asset, &spec, &layout);
    assert_eq!(diag.width_px, Some(200));
    assert_eq!(diag.severity, DpiSeverity::Critical);
    assert!(diag.effective_dpi.unwrap() < 100.0);

    let (mime, out_bytes) = prepare_image_for_print(&asset, &spec);
    assert_eq!(mime, "image/png");
    let decoded = image::load_from_memory(&out_bytes).unwrap();
    assert_eq!(decoded.color(), image::ColorType::L8);
}

#[test]
fn portable_quire_archive_smart_typography_dry_run_and_nudge_loop() {
    let Some(fonts) = load_test_font() else {
        return;
    };
    let mut assets = AssetStore::default();
    assets.insert("orn", "image/svg+xml", b"<svg/>".to_vec());

    let work = Work {
        metadata: WorkMetadata {
            title: "Archive Round-Trip".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1 -- \"Test\"".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text(
                "A \"quoted\" sentence... ".repeat(40),
            )])],
            children: Vec::new(),
        }],
        assets,
    };

    let project = Project::from_work(work);
    let archive_bytes = export_project_archive(&project).expect("export .quire");
    let restored = import_project_archive(&archive_bytes).expect("import .quire");
    assert_eq!(restored.work.metadata.title, "Archive Round-Trip");
    assert_eq!(
        restored
            .work
            .assets
            .get(&AssetId("orn".into()))
            .unwrap()
            .bytes,
        b"<svg/>"
    );

    let mut session = QuireSession::new();
    let font_path = Path::new("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf");
    session.add_font_bytes(std::fs::read(font_path).unwrap());
    let _ = fonts;
    session
        .load_project_archive(&archive_bytes)
        .expect("session load archive");

    // Dry-run returns concrete diff samples without mutating the work!
    let dry = session.apply_smart_typography(None, true).unwrap();
    assert!(dry.dry_run);
    assert_eq!(dry.titles_modified, 1);
    assert_eq!(dry.blocks_modified, 1);
    assert_eq!(dry.samples.len(), 2);
    assert!(session.project().unwrap().work.tree[0].title.contains("--"));

    let applied = session.apply_smart_typography(None, false).unwrap();
    assert!(!applied.dry_run);
    assert!(session.project().unwrap().work.tree[0].title.contains('—'));

    let mut overrides = BTreeMap::new();
    overrides.insert(
        NodeId(1),
        Some(ChapterOverride {
            leading_delta_pt: -0.4,
            tracking_em: -0.005,
            drop_cap_asset: None,
        }),
    );
    let view = session
        .set_typography(
            1,
            TypographyPatch {
                chapter_overrides: overrides,
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(view.layout.chapter_overrides.len(), 1);

    let diag = session.compile_and_inspect(1).expect("compile");
    assert!(diag.total_pages >= 3);
}

#[test]
fn preview_chapter_renders_capped_svg_and_pdf_pages_fast() {
    let Some(_) = load_test_font() else {
        return;
    };

    let long_para = Block::Paragraph(vec![Inline::Text(
        "The bookbinder folded crisp cotton sheets into four-leaf signatures, checking each folio edge with a bone folder. "
            .repeat(8),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Preview Engine Book".into(),
            authors: vec!["Secret Author Name".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1: Long Opening".into(),
                blocks: (0..22).map(|_| long_para.clone()).collect(),
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2: Unused In Preview".into(),
                blocks: (0..40).map(|_| long_para.clone()).collect(),
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
    };

    let mut session = QuireSession::new();
    let font_path = Path::new("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf");
    session.add_font_bytes(std::fs::read(font_path).unwrap());
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    session.load_project_archive(&archive).unwrap();

    // SVG preview capped at 2 pages (out of a longer multi-page chapter).
    let svg_preview = session
        .preview_chapter(1, None, 2, PreviewFormat::Svg)
        .expect("svg preview must succeed");
    assert_eq!(svg_preview.node_id, NodeId(1));
    assert!(
        svg_preview.total_chapter_pages >= 3,
        "expected multi-page chapter, got {}",
        svg_preview.total_chapter_pages
    );
    assert_eq!(svg_preview.rendered_pages, 2);
    assert_eq!(svg_preview.svgs.len(), 2);
    assert!(svg_preview.pdf_bytes.is_none());
    for svg in &svg_preview.svgs {
        assert!(svg.contains("<svg"), "expected valid SVG output");
    }

    // PDF preview capped at 2 pages.
    let pdf_preview = session
        .preview_chapter(1, Some(NodeId(1)), 2, PreviewFormat::Pdf)
        .expect("pdf preview must succeed");
    assert_eq!(pdf_preview.rendered_pages, 2);
    assert!(pdf_preview.svgs.is_empty());
    let pdf_bytes = pdf_preview.pdf_bytes.expect("pdf bytes must exist");
    let parsed = lopdf::Document::load_mem(&pdf_bytes).expect("preview PDF must load");
    assert_eq!(parsed.get_pages().len(), 2);
}

#[test]
fn trace_buffer_records_error_causes_enforces_cap_and_leaks_zero_book_text() {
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

    // Trigger a chained error (compile with no fonts loaded -> SessionError::Typeset -> TypesetError::NoFonts).
    let err = session
        .compile_and_inspect(1)
        .expect_err("compile without fonts must fail");
    assert!(err.to_string().contains("typesetting failed"));

    // Trigger an import error containing an archive entry path to verify redaction.
    struct FailingImporter;
    impl quire_core::importer::Importer for FailingImporter {
        fn format_id(&self) -> &'static str {
            "mock"
        }
        fn can_import(&self, _: &str, _: &[u8]) -> bool {
            true
        }
        fn import(&self, _: &[u8]) -> Result<Work, quire_core::importer::ImportError> {
            Err(quire_core::importer::ImportError::InvalidArchive(
                "OEBPS/secret_book_chapter_99.xhtml: corrupted stream".into(),
            ))
        }
    }
    let _ = session.import_source(&FailingImporter, b"bad");

    let bundle = session.export_trace_report();
    assert!(bundle.traces.len() >= 3);
    let compile_ev = bundle
        .traces
        .iter()
        .find(|e| e.op == "compile_book")
        .unwrap();
    assert_eq!(compile_ev.level, TraceLevel::Error);
    assert_eq!(compile_ev.error.as_deref(), Some("typesetting failed"));
    assert_eq!(compile_ev.causes, vec!["no fonts loaded in font registry"]);
    assert!(compile_ev.duration_ms.is_some());

    // Privacy check: serialized diagnostic bundle must contain ZERO book text, titles, TOC titles, or paths.
    let serialized = serde_json::to_string(&bundle).unwrap();
    assert!(!serialized.contains(secret_phrase));
    assert!(!serialized.contains(secret_title));
    assert!(!serialized.contains(secret_author));
    assert!(!serialized.contains(secret_toc));
    assert!(!serialized.contains("CHAPTER_SECRET_HEADING"));
    assert!(!serialized.contains("secret_book_chapter_99"));
    assert!(serialized.contains("<redacted-path>"));

    // Ring buffer eviction check.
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
fn colliding_asset_names_archive_roundtrip_and_missing_asset_rejected() {
    let mut assets = AssetStore::default();
    assets.insert("images/a.png", "image/png", b"IMG_SLASH".to_vec());
    assets.insert("images_a.png", "image/png", b"IMG_UNDER".to_vec());
    let work = Work {
        metadata: WorkMetadata {
            title: "Asset Keys".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text("Body".into())])],
            children: Vec::new(),
        }],
        assets,
    };
    let project = Project::from_work(work);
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

    // Archive with manifest referencing an asset whose blob is missing must return Err, not empty bytes.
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
}

#[test]
fn extreme_signature_setting_and_pagination_overflow_never_panic() {
    let mut session = QuireSession::new();
    let work = Work {
        metadata: WorkMetadata {
            title: "Bounds".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text("Hello".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
    };
    let archive = export_project_archive(&Project::from_work(work)).unwrap();
    session.load_project_archive(&archive).unwrap();

    // Pagination overflow should safely clamp, never panic.
    let s = session.inspect_structure(usize::MAX - 2, 100).unwrap();
    assert!(s.tree.is_empty());
    let c = session
        .read_chapter(NodeId(1), usize::MAX - 2, 100)
        .unwrap();
    assert!(c.blocks.is_empty());

    // Extreme sheets_per_signature (which would wrap `s * 4` to 0) is rejected cleanly.
    let err = session
        .set_imposition(
            1,
            ImpositionPatch {
                sheets_per_signature: Some(usize::MAX / 4 + 1),
                ..Default::default()
            },
        )
        .expect_err("out-of-range sheets_per_signature must be rejected");
    assert!(err.to_string().contains("sheets_per_signature"));
}
