use std::collections::BTreeMap;

use quire_core::images::DpiSeverity;
use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DEFAULT_PAPER_CALIPER_MM,
    Inline, LayoutSpec, LiteraryNode, MM_TO_PT, NodeId, NodeKind, PageDirection,
    PageNumberPosition, PhysicalBook, SourceWritingMode, TextDirection, TocConfig, TocStyle, Work,
    WorkMetadata,
};
use quire_core::session::{TocPatch, TypographyPatch};
use quire_core::typeset::{
    PreviewFormat, compile_book, compile_document_with_library, new_library,
};

use crate::common;

#[test]
fn exact_baseline_leading_and_chapter_top_space_measured_on_frames() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let para = Block::paragraph(vec![Inline::Text(
        "The bookbinder folded linen sheets into crisp signatures and measured every baseline with a typometer gauge. "
            .repeat(8),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Geometry Test".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1: Baseline Precision".into(),
            blocks: vec![para.clone(), para],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let measure = |leading_pt: f64, top_space_mm: f64, delta: f64| -> (f64, f64) {
        let mut layout = LayoutSpec {
            font_size_pt: 10.0,
            leading_pt,
            chapter_top_space_mm: top_space_mm,
            include_title_page: false,
            ..LayoutSpec::default()
        };
        if delta != 0.0 {
            layout
                .chapter_overrides
                .entry(NodeId(1))
                .or_default()
                .leading_delta_pt = delta;
        }
        let book = PhysicalBook {
            id: 1,
            title: work.metadata.title.clone(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            toc: TocConfig {
                enabled: false,
                ..Default::default()
            },
            layout: layout.clone(),
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        let (doc, _, _) = compile_document_with_library(
            &work,
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            &ImpositionSpec::default(),
        )
        .expect("compile document");

        let min_y = layout.margin_top_mm * MM_TO_PT - 2.0;
        let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 2.0;
        let lines = common::extract_frame_lines(&doc.pages()[0].frame, min_y, max_y);
        assert!(
            lines.len() >= 6,
            "expected heading + >=5 body lines, got {}",
            lines.len()
        );

        let heading_y = lines[0].y_pt;
        // Consecutive body lines inside the first paragraph (indices 2..5) must advance by exact leading_pt.
        let diffs: Vec<f64> = lines[2..5]
            .windows(2)
            .map(|w| w[1].y_pt - w[0].y_pt)
            .collect();
        let avg_leading = diffs.iter().sum::<f64>() / diffs.len() as f64;
        (heading_y, avg_leading)
    };

    let (heading_y_10, leading_13_5) = measure(13.5, 10.0, 0.0);
    let (heading_y_28, leading_16_0) = measure(16.0, 28.0, 0.0);

    for (delta, expected) in [(-4.0, 10.0), (-1.5, 10.0), (-0.5, 11.0), (1.0, 12.5)] {
        let (_, pitch) = measure(11.5, 10.0, delta);
        assert!(
            (pitch - expected).abs() <= 0.01,
            "{delta} pt gave {pitch} pt"
        );
    }

    assert!(
        (leading_13_5 - 13.5).abs() <= 0.25,
        "expected exact 13.5 pt baseline-to-baseline leading, measured {leading_13_5:.3} pt"
    );
    assert!(
        (leading_16_0 - 16.0).abs() <= 0.25,
        "expected exact 16.0 pt baseline-to-baseline leading, measured {leading_16_0:.3} pt"
    );

    let shift_mm = (heading_y_28 - heading_y_10) / MM_TO_PT;
    assert!(
        (shift_mm - 18.0).abs() <= 1.5,
        "expected chapter_top_space_mm 10 -> 28 to shift heading down by ~18 mm, measured {shift_mm:.2} mm"
    );
}

#[test]
fn literary_dividers_multilevel_toc_blank_versos_and_rich_blocks() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    // Uneven hierarchy: Volume I contains Part A -> Chapter 1 AND a direct Chapter 2 (no Part),
    // verifying per-chapter heading levels & label-disambiguated divider styling.
    let work = Work {
        metadata: WorkMetadata {
            title: "Chronicle".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(100),
            kind: NodeKind::Volume,
            title: "Volume I: The Bindery".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(10),
                    kind: NodeKind::Part,
                    title: "Part I: The Lantern".into(),
                    blocks: Vec::new(),
                    children: vec![LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1: First Watch".into(),
                        blocks: vec![
                            Block::paragraph(vec![
                                Inline::Text("1984. The city clock struck thirteen with H".into()),
                                Inline::Subscript("2".into()),
                                Inline::Text("O mist".into()),
                                Inline::Footnote(vec![Inline::Text(
                                    "Archival note from the bindery ledger.".into(),
                                )]),
                                Inline::Text(" across the quay.".into()),
                            ]),
                            Block::list(
                                true,
                                vec![
                                    vec![Inline::Text("Fold sheets cleanly".into())],
                                    vec![Inline::Text("Sew linen signatures".into())],
                                ],
                            ),
                            Block::Table {
                                headers: vec![
                                    vec![Inline::Text("Tool".into())],
                                    vec![Inline::Text("Purpose".into())],
                                ],
                                rows: vec![vec![
                                    vec![Inline::Text("Bone folder".into())],
                                    vec![Inline::Text("Crease folio fold".into())],
                                ]],
                            },
                        ],
                        children: Vec::new(),
                    }],
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2: Direct Under Volume".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "The waxed linen thread pulled tight along the kettle stitch. ".repeat(10),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: Some("Book I".into()),
        subtitle_pattern: None,
        author_line: Some("Quire".into()),
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: TocConfig {
            enabled: true,
            title: "Contents".into(),
            style: TocStyle::Classic,
            depth: 3,
        },
        layout: LayoutSpec::default(),
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };

    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ImpositionSpec::default(),
    )
    .expect("compile hierarchical book");

    // Blank versos (page 2 after Title, page 4 after TOC, etc.) must have zero header/folio text.
    assert!(
        diag.blank_verso_pages.contains(&2) && diag.blank_verso_pages.contains(&4),
        "expected blank versos on pages 2 & 4, got {:?}",
        diag.blank_verso_pages
    );
    assert_eq!(diag.widows_and_orphans.len(), 0);

    // TOC page (page 3, index 2) must list Volume, Part, AND both uneven-depth Chapters.
    let toc_lines = common::extract_frame_lines(&doc.pages()[2].frame, 0.0, 700.0);
    let toc_text: String = toc_lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        toc_text.contains("Volume I: The Bindery")
            && toc_text.contains("Part I: The Lantern")
            && toc_text.contains("Chapter 1: First Watch")
            && toc_text.contains("Chapter 2: Direct Under Volume"),
        "expected uneven-depth TOC entries; got:\n{toc_text}"
    );

    let all_pages_text: Vec<String> = doc
        .pages()
        .iter()
        .map(|p| {
            common::extract_frame_lines(&p.frame, 0.0, 700.0)
                .into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("\n")
        })
        .collect();

    // Divider pages (Volume I / Part I) must NOT display running headers or numeric page folios.
    let vol_divider_idx = all_pages_text
        .iter()
        .enumerate()
        .skip(3)
        .find(|(_, t)| t.trim() == "Volume I: The Bindery")
        .map(|(i, _)| i)
        .expect("Volume I divider page must contain only its divider title (no header/folio)");
    assert!(vol_divider_idx >= 4);

    // Chapter 2 sits directly under Volume I (heading level 2), yet must render as a chapter
    // WITH its body paragraph on the same page (NOT mis-styled as a Part divider page).
    assert!(
        all_pages_text
            .iter()
            .any(|t| t.contains("Chapter 2: Direct Under Volume") && t.contains("kettle stitch")),
        "unevenly nested chapter must render as a chapter rather than a Part divider"
    );

    // Verify leading year escaping, Subscript, Footnote, List, and Table all rendered cleanly.
    assert!(
        all_pages_text
            .iter()
            .any(|t| t.contains("1984. The city clock")),
        "leading '1984. ' must stay a paragraph, not a Typst numbered list"
    );
    assert!(
        all_pages_text
            .iter()
            .any(|t| t.contains("Archival note from the bindery ledger")),
        "Inline::Footnote must render at page bottom"
    );
    assert!(
        all_pages_text
            .iter()
            .any(|t| t.contains("Fold sheets cleanly") && t.contains("Sew linen signatures")),
        "Block::List items must render"
    );
    assert!(
        all_pages_text.iter().any(|t| t.contains("Bone folder")),
        "Block::Table content must render in PDF"
    );
}

#[test]
fn chapter_start_modes_preview_chapter_nudge_and_layout_warnings() {
    let para = Block::paragraph(vec![Inline::Text(
        "The bookbinder folded crisp cotton sheets into four-leaf signatures, checking each folio edge with a bone folder. "
            .repeat(6),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Modes & Warnings".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: (1..=4)
            .map(|i| LiteraryNode {
                id: NodeId(i),
                kind: NodeKind::Chapter,
                title: format!("Chapter {i}"),
                blocks: if i == 1 {
                    (0..16).map(|_| para.clone()).collect()
                } else {
                    vec![para.clone()]
                },
                children: Vec::new(),
            })
            .collect(),
        assets: AssetStore::default(),
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };

    // Chapter start modes: Recto >= NextPage > SamePage.
    let d_recto = session.compile_and_inspect(1).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_start: Some(ChapterStart::NextPage),
                chapter_heading_style: Some(ChapterHeadingStyle::Ornamental),
                page_number_position: Some(PageNumberPosition::TopOuter),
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
    assert!(d_next.total_pages <= d_recto.total_pages);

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
    assert!(d_same.total_pages < d_recto.total_pages);

    // Fast single-chapter preview (SVG & PDF) respects max_pages cap.
    let svg_prev = session
        .preview_chapter(1, Some(NodeId(1)), 2, PreviewFormat::Svg)
        .expect("svg preview");
    assert!(svg_prev.total_chapter_pages >= 3);
    assert!(svg_prev.truncated && !svg_prev.total_pages_estimated);
    assert_eq!(svg_prev.rendered_pages, 2);
    assert!(svg_prev.svgs.iter().all(|s| s.contains("<svg")));

    let pdf_prev = session
        .preview_chapter(1, Some(NodeId(1)), 2, PreviewFormat::Pdf)
        .expect("pdf preview");
    let parsed = lopdf::Document::load_mem(pdf_prev.pdf_bytes.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.get_pages().len(), 2);

    // Nudge dry-run leaves chapter_overrides completely untouched, AND max_leading_delta_pt < 0.12
    // (including 0.0 and 0.1) MUST NEVER panic!
    for small_lead in [0.0, 0.05, 0.1, 0.5] {
        let nudge_dry = session
            .nudge_trailing_pages(1, small_lead, 0.01, true)
            .unwrap();
        assert!(nudge_dry.dry_run);
    }
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );

    // Overlong unbreakable inline run (like MoL's adjacent unspaced `<em>` tokens) soft-wraps
    // cleanly without clipping off paper, and corrupt JPEG images compile safely with a named warning.
    let mut bad_assets = AssetStore::default();
    bad_assets.insert("OEBPS/corrupt.jpg", "image/jpeg", vec![0xFF, 0xD8, 0x00]);
    let edge_work = Work {
        metadata: WorkMetadata {
            title: "Edge Wrap & Bad Image".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "1. Numbered Heading".into(),
            blocks: vec![
                Block::paragraph(
                    [
                        "Greetings,",
                        "Zorian",
                        "Kazinski,",
                        "I",
                        "have",
                        "been",
                        "wanting",
                        "to",
                        "meet",
                        "you",
                        "for",
                        "a",
                        "while",
                        "now.",
                        "You",
                        "and",
                        "I",
                        "need",
                        "to",
                        "have",
                        "a",
                        "long,",
                        "looong",
                        "talk…",
                    ]
                    .into_iter()
                    .map(|w| Inline::Emphasis(vec![Inline::Text(w.into())]))
                    .collect(),
                ),
                Block::Image {
                    asset_id: AssetId("OEBPS/corrupt.jpg".into()),
                    alt: "Broken scan".into(),
                    caption: Some("1) Numbered Caption".into()),
                },
            ],
            children: Vec::new(),
        }],
        assets: bad_assets,
        ..Default::default()
    };
    let Some(mut edge_session) = common::make_session(edge_work, true) else {
        return;
    };
    let edge_diag = edge_session
        .compile_and_inspect(1)
        .expect("corrupt image must not crash whole book compile");
    assert!(
        edge_diag
            .warnings
            .iter()
            .any(|w| w.contains("OEBPS/corrupt.jpg") && w.contains("unreadable image")),
        "expected named unreadable-image warning, got {:?}",
        edge_diag.warnings
    );
    assert!(
        !edge_diag
            .warnings
            .iter()
            .any(|w| w.contains("clipped past trim edge")),
        "soft-wrapped unspaced run must not clip off paper; got {:?}",
        edge_diag.warnings
    );
    let edge_imgs = edge_session.inspect_images(1).unwrap();
    assert_eq!(edge_imgs[0].severity, DpiSeverity::Critical);

    // Missing font family, missing glyphs (CJK/fleuron), thin inner margin, and static Index
    // all surface actionable warnings rather than silently degrading print quality.
    let warned_work = Work {
        metadata: WorkMetadata {
            title: "Warnings Check".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Volume,
                title: "Volume I: Outer Container".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1: Missing Glyphs".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Body text with untranslatable CJK 漢字 and fleuron ❦.".into(),
                    )])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "Index".into(),
                blocks: vec![Block::list(
                    false,
                    vec![
                        vec![Inline::Text("Binding, 14, 22".into())],
                        vec![Inline::Text("Headbands, 41-44".into())],
                        vec![Inline::Text("Linen thread, 88.".into())],
                    ],
                )],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut w_session) = common::make_session(warned_work, true) else {
        return;
    };
    w_session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("Nonexistent Craft Serif 999".into()),
                margin_inner_mm: Some(5.0),
                ..Default::default()
            },
        )
        .unwrap();
    let warned = w_session.compile_and_inspect(1).unwrap();
    assert!(
        warned
            .warnings
            .iter()
            .any(|w| w.contains("Nonexistent Craft Serif 999")),
        "expected missing-font warning, got {:?}",
        warned.warnings
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|w| w.contains("no glyph in loaded fonts")),
        "expected missing-glyph warning for CJK/fleuron, got {:?}",
        warned.warnings
    );
    assert!(
        warned.structured_warnings.iter().any(|w| matches!(
            w.detail,
            Some(quire_core::diagnostics::WarningDetail::InnerGutterNarrow {
                inner_mm: 5.0, recommended_mm, ..
            }) if recommended_mm > 5.0
        )),
        "expected narrow inner-margin warning, got {:?}",
        warned.warnings
    );
    assert!(
        warned
            .warnings
            .iter()
            .any(|w| w.contains("Index") && w.contains("page numbers")),
        "expected static source Index warning, got {:?}",
        warned.warnings
    );

    // preview_chapter on a chapter nested inside a Volume must preview the chapter directly
    // (NOT spend page 1 on the outer Volume divider!).
    let nested_prev = w_session
        .preview_chapter(1, Some(NodeId(1)), 1, PreviewFormat::Svg)
        .expect("nested chapter preview");
    assert_eq!(nested_prev.total_chapter_pages, 1);
    assert_eq!(nested_prev.rendered_pages, 1);
}

#[test]
fn custom_pages_ornament_height_toc_bold_and_scene_break_sticky() {
    let svg_art = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 180"><rect width="120" height="180" fill="#222"/><circle cx="60" cy="90" r="30" fill="#eee"/></svg>"##;
    let svg_orn = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 60 20"><circle cx="30" cy="10" r="8" fill="#111"/></svg>"##;

    let work = Work {
        metadata: WorkMetadata {
            title: "Mother of Learning".into(),
            authors: vec!["nobody103".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Book,
            title: "Book 1".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Good Morning Brother".into(),
                    blocks: vec![
                        Block::paragraph(vec![Inline::Text(
                            "Zorian woke up early to the sound of shouting down the hall.".into(),
                        )]),
                        Block::SceneBreak,
                        Block::Heading {
                            level: 2,
                            content: vec![Inline::Text("Afternoon".into())],
                            align: None,
                        },
                        Block::paragraph(vec![Inline::Text(
                            "The academy train departed promptly at noon.".into(),
                        )]),
                    ],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Cyoria".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "The grand city stretched across the river valley.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    session
        .add_custom_asset("hat-orn", "image/svg+xml", svg_orn.to_vec())
        .unwrap();
    session
        .add_custom_asset("title-art", "image/svg+xml", svg_art.to_vec())
        .unwrap();
    session
        .add_custom_asset("divider-art", "image/svg+xml", svg_art.to_vec())
        .unwrap();
    session
        .add_custom_asset("end-art", "image/svg+xml", svg_art.to_vec())
        .unwrap();

    // 1. Reject out-of-range scene_break_height_mm.
    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    scene_break_height_mm: Some(2.0),
                    ..Default::default()
                },
            )
            .is_err()
    );

    // 2. Allow keep_with_next on SceneBreak (index 1) and Heading (index 2) as well as Paragraph.
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![0, 1, 2]));
    let mut div_assets = BTreeMap::new();
    div_assets.insert(NodeId(10), Some(AssetId("divider-art".into())));
    let view = session
        .set_typography(
            1,
            TypographyPatch {
                subtitle: Some(Some("Book 1".into())),
                scene_break_asset: Some(Some(AssetId("hat-orn".into()))),
                scene_break_height_mm: Some(16.0),
                include_end_page: Some(true),
                toc: Some(quire_core::session::TocPatch {
                    enabled: Some(true),
                    depth: Some(2),
                    ..Default::default()
                }),
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect(
            "set typography with ornament height, sticky scene break, end page, and TOC depth 2",
        );
    assert!((view.layout.scene_break_height_mm - 16.0).abs() < 1e-6);
    assert!(view.layout.include_end_page);
    assert_eq!(view.subtitle.as_deref(), Some("Book 1"));

    // 3. Direct container half-title divider preview works without compiling the whole book!
    let div_prev = session
        .preview_chapter_window(1, Some(NodeId(10)), 4, 0, false, PreviewFormat::Svg)
        .expect("direct container divider preview");
    assert_eq!(div_prev.node_id, NodeId(10));
    assert_eq!(div_prev.title, "Book 1");
    assert_eq!(div_prev.rendered_pages, 1);
    assert_eq!(div_prev.svgs.len(), 1);

    // 4. Verify Typst source has bold TOC L1, custom scene_break_height_mm (~45.35pt), sticky scene break, and default End of Book 1.
    let proj = session.project().unwrap();
    let vol = proj.volume(1).unwrap();
    let nodes: Vec<&LiteraryNode> = proj
        .work()
        .unwrap()
        .expand_node_ids(&vol.node_ids)
        .unwrap()
        .into_iter()
        .filter_map(|id| proj.work().unwrap().find_node(id))
        .collect();
    let mut prepared = std::collections::HashMap::new();
    prepared.insert(
        AssetId("hat-orn".into()),
        quire_core::typeset::PreparedAsset {
            vpath: "/assets/hat.svg".into(),
            width_px: None,
            height_px: None,
            intrinsic_size: None,
            faded_vpaths: Default::default(),
        },
    );
    let typst_src = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        vol,
        &nodes,
        &prepared,
        &BTreeMap::new(),
    );
    assert!(
        typst_src.contains("#show outline.entry.where(level: 1): set text(weight: \"bold\")"),
        "TOC level 1 must be bold when containers exist and depth >= 2"
    );
    assert!(
        typst_src.contains("sticky: true") && typst_src.contains("height: 45.35pt"),
        "SceneBreak must honor keep_with_next sticky: true and 16mm (~45.35pt) height"
    );
    assert!(
        typst_src.contains("End of Book 1"),
        "End-of-Volume page must default to 'End of <subtitle>'"
    );

    // 5. Full compile reports special_pages markers (title_page, divider_page, end_page).
    let diag = session
        .compile_and_inspect(1)
        .expect("compile with special pages");
    assert!(
        diag.special_pages
            .iter()
            .any(|p| p.kind == quire_core::diagnostics::SpecialPageKind::TitlePage),
        "special_pages must include TitlePage: {:?}",
        diag.special_pages
    );
    assert!(
        diag.special_pages.iter().any(|p| {
            p.kind == quire_core::diagnostics::SpecialPageKind::DividerPage
                && p.node_id == Some(NodeId(10))
        }),
        "special_pages must include DividerPage for Book 1: {:?}",
        diag.special_pages
    );
    assert!(
        diag.special_pages
            .iter()
            .any(|p| p.kind == quire_core::diagnostics::SpecialPageKind::EndPage),
        "special_pages must include EndPage: {:?}",
        diag.special_pages
    );

    // 6. Attach custom full-page artwork for Title, Divider, and End pages; compile + archive round-trip!
    session
        .set_typography(
            1,
            TypographyPatch {
                title_page_asset: Some(Some(AssetId("title-art".into()))),
                divider_page_assets: div_assets,
                end_page_asset: Some(Some(AssetId("end-art".into()))),
                ..Default::default()
            },
        )
        .expect("attach custom full-page artworks");
    let diag_art = session
        .compile_and_inspect(1)
        .expect("compile with full-page custom artworks");
    // TitlePage + ContentsPage (TOC enabled) + DividerPage + EndPage.
    assert_eq!(diag_art.special_pages.len(), 4);
    assert!(
        diag_art
            .special_pages
            .iter()
            .any(|p| p.kind == quire_core::diagnostics::SpecialPageKind::ContentsPage)
    );

    // Previewing the container divider with custom artwork renders 1 clean page.
    let div_art_prev = session
        .preview_chapter_window(1, Some(NodeId(10)), 4, 0, false, PreviewFormat::Svg)
        .expect("custom artwork divider preview");
    assert_eq!(div_art_prev.rendered_pages, 1);

    // Export .quire archive -> must embed all 4 custom assets and reload cleanly.
    let archive = session.export_project_archive().expect("export archive");
    let mut reloaded = quire_core::session::QuireSession::new();
    if let Some(fb) = common::load_test_font_bytes() {
        reloaded.add_font_bytes(fb);
    }
    reloaded
        .load_project_archive(&archive)
        .expect("reload archive with custom page artworks");
    let reloaded_view = reloaded.get_volume_settings(1).unwrap();
    assert_eq!(
        reloaded_view.layout.title_page_asset,
        Some(AssetId("title-art".into()))
    );
    assert_eq!(
        reloaded_view.layout.divider_page_assets.get(&NodeId(10)),
        Some(&AssetId("divider-art".into()))
    );
    assert_eq!(
        reloaded_view.layout.end_page_asset,
        Some(AssetId("end-art".into()))
    );

    // Ungrouping the container cleans up divider_page_assets so validation stays clean.
    reloaded
        .ungroup_literary(NodeId(10))
        .expect("ungroup Book 1");
    assert!(
        reloaded
            .get_volume_settings(1)
            .unwrap()
            .layout
            .divider_page_assets
            .is_empty()
    );
}

#[test]
fn continuation_physical_book_does_not_repeat_divider_of_volume_opened_earlier() {
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::structure::PhysicalSplitSpec;

    let chapter = |id: u32| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "The clown smiled beneath the crimson moon. ".repeat(12),
        )])],
        children: Vec::new(),
    };
    let volume = |id: u32, title: &str, children: Vec<LiteraryNode>| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Volume,
        title: title.into(),
        blocks: Vec::new(),
        children,
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Mysteries".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![
            volume(
                10,
                "Volume 1: Clown",
                vec![chapter(1), chapter(2), chapter(3)],
            ),
            volume(20, "Volume 2: Faceless", vec![chapter(4)]),
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let split = |title: &str, ids: &[u32]| PhysicalSplitSpec {
        title: title.into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: Some(true),
        toc: Some(TocPatch {
            enabled: Some(true),
            depth: Some(2),
            ..Default::default()
        }),
    };
    session
        .set_physical_splits(vec![split("Book 1", &[1, 2]), split("Book 2", &[3, 4])])
        .unwrap();
    let project = session.project().unwrap();
    assert!(project.containers_continued_in(1).is_empty());
    assert_eq!(
        project
            .containers_continued_in(2)
            .into_iter()
            .collect::<Vec<_>>(),
        vec![NodeId(10)]
    );

    let dividers = |diag: &quire_core::diagnostics::BookDiagnostics| -> Vec<NodeId> {
        diag.special_pages
            .iter()
            .filter(|p| p.kind == SpecialPageKind::DividerPage)
            .filter_map(|p| p.node_id)
            .collect()
    };
    let book1 = session.compile_and_inspect(1).unwrap();
    assert_eq!(
        dividers(&book1),
        vec![NodeId(10)],
        "{:?}",
        book1.special_pages
    );
    let book2 = session.compile_and_inspect(2).unwrap();
    assert_eq!(
        dividers(&book2),
        vec![NodeId(20)],
        "Book 2 continues Volume 1 (no divider) and opens Volume 2 (divider): {:?}",
        book2.special_pages
    );
    // Previewing the continued container in Book 2 shows its first chapter there, not a
    // half-title page that Book 2 never prints; in Book 1 it still previews the divider.
    let cont = session
        .preview_chapter(2, Some(NodeId(10)), 1, PreviewFormat::Svg)
        .unwrap();
    assert_eq!(cont.node_id, NodeId(3));
    let opening = session
        .preview_chapter(1, Some(NodeId(10)), 1, PreviewFormat::Svg)
        .unwrap();
    assert_eq!(opening.node_id, NodeId(10));

    // Book 2 continues Volume 1 until the split explicitly removes Book 1.
    session
        .update_node(NodeId(1), None, None, Some(true))
        .unwrap();
    assert!(
        session
            .update_node(NodeId(2), None, None, Some(true))
            .is_err()
    );
    assert_eq!(
        dividers(&session.compile_and_inspect(2).unwrap()),
        [NodeId(20)]
    );
    session
        .set_physical_splits(vec![split("Book 2", &[3, 4])])
        .unwrap();
    session
        .update_node(NodeId(2), None, None, Some(true))
        .unwrap();
    let book2 = session.compile_and_inspect(1).unwrap();
    assert_eq!(
        dividers(&book2),
        vec![NodeId(10), NodeId(20)],
        "{:?}",
        book2.special_pages
    );
}

#[test]
fn toc_pdf_text_layer_omits_invisible_joiners_and_bidi_controls_across_styles_and_directions() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    for extra in [
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(extra) {
            fonts.add_font_bytes(bytes);
        }
    }
    let library = new_library();

    let build_work = |rtl: bool| -> Work {
        let body_text = if rtl {
            "هذا نص تجريبي لفصل في الكتاب العربي. ".repeat(12)
        } else {
            "The bookbinder folded linen sheets into crisp signatures. ".repeat(12)
        };
        Work {
            metadata: WorkMetadata {
                title: if rtl {
                    "كتاب تجريبي"
                } else {
                    "Clean TOC Book"
                }
                .into(),
                language: Some(if rtl { "ar" } else { "en" }.into()),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(10),
                kind: NodeKind::Part,
                title: if rtl {
                    "الجزء الأول"
                } else {
                    "Part I: Prologue"
                }
                .into(),
                blocks: Vec::new(),
                children: vec![
                    LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: if rtl {
                            "الفصل الأول: البداية".into()
                        } else {
                            "Chapter 1: A Long Opening Title That Wraps Cleanly Across Two Full Lines Even in Compact Print".into()
                        },
                        blocks: vec![Block::paragraph(vec![Inline::Text(body_text.clone())])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: if rtl {
                            "Chapter 2"
                        } else {
                            "Chapter 2: Epilogue"
                        }
                        .into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(body_text)])],
                        children: Vec::new(),
                    },
                ],
            }],
            source_page_direction: Some(if rtl {
                PageDirection::Rtl
            } else {
                PageDirection::Ltr
            }),
            source_writing_mode: Some(if rtl {
                SourceWritingMode::HorizontalRtl
            } else {
                SourceWritingMode::HorizontalLtr
            }),
            ..Default::default()
        }
    };

    for rtl in [false, true] {
        let work = build_work(rtl);
        for style in [TocStyle::Classic, TocStyle::Clean, TocStyle::Compact] {
            let layout = LayoutSpec {
                include_title_page: false,
                text_direction: if rtl {
                    TextDirection::Rtl
                } else {
                    TextDirection::Ltr
                },
                page_direction: if rtl {
                    PageDirection::Rtl
                } else {
                    PageDirection::Ltr
                },
                ..LayoutSpec::default()
            };
            let book = PhysicalBook {
                id: 1,
                title: work.metadata.title.clone(),
                subtitle: None,
                subtitle_pattern: None,
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(2)],
                toc: TocConfig {
                    enabled: true,
                    title: if rtl {
                        "المحتويات"
                    } else {
                        "Contents"
                    }
                    .into(),
                    style,
                    depth: 2,
                },
                layout,
                imposition: ImpositionSpec {
                    printer_checked: true,
                    ..Default::default()
                },
                paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
            };

            let (doc, diag, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile document with TOC");
            let non_glyph_warnings: Vec<_> = diag
                .structured_warnings
                .iter()
                .filter(|w| {
                    !matches!(
                        w.detail,
                        Some(
                            quire_core::diagnostics::WarningDetail::MissingGlyphs { .. }
                                | quire_core::diagnostics::WarningDetail::FallbackFontUsed { .. }
                                | quire_core::diagnostics::WarningDetail::BodyFontNoCoverage { .. }
                        )
                    )
                })
                .collect();
            assert!(
                non_glyph_warnings.is_empty(),
                "unexpected compile warnings for rtl={rtl} style={style:?}: {non_glyph_warnings:?}"
            );

            // Check Typst frame text on page 1 (TOC page) has zero invisible U+2060 / U+202B / U+202C.
            let toc_lines = common::extract_frame_lines(&doc.pages()[0].frame, 0.0, 700.0);
            let frame_text: String = toc_lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            for forbidden in ['\u{2060}', '\u{202B}', '\u{202C}'] {
                assert!(
                    !frame_text.contains(forbidden),
                    "TOC frame text contains U+{:04X} for rtl={rtl} style={style:?}: {frame_text:?}",
                    forbidden as u32
                );
            }
            let expects_dots = matches!(style, TocStyle::Classic | TocStyle::Compact);
            assert_eq!(
                frame_text.contains(". . ."),
                expects_dots,
                "leader dot mismatch for rtl={rtl} style={style:?}: {frame_text:?}"
            );

            // Verify actual TOC visual layout geometry: level-2 indentation, wrapped titles,
            // and page numbers aligned to the end edge of the content area.
            let page_w_pt = doc.pages()[0].frame.width().to_pt();
            if !rtl {
                let part_line = toc_lines
                    .iter()
                    .find(|l| l.text.contains("Part I: Prologue"))
                    .expect("LTR TOC part line");
                let ch1_start = toc_lines
                    .iter()
                    .find(|l| l.text.contains("Chapter 1:"))
                    .expect("LTR TOC Chapter 1 first line");
                let ch1_end = toc_lines
                    .iter()
                    .find(|l| l.text.contains("Print"))
                    .unwrap_or_else(|| {
                        panic!("LTR TOC Chapter 1 end line not found: {toc_lines:#?}")
                    });
                let ch2_line = toc_lines
                    .iter()
                    .find(|l| l.text.contains("Chapter 2: Epilogue"))
                    .unwrap_or_else(|| panic!("LTR TOC Chapter 2 line not found: {toc_lines:#?}"));
                assert!(
                    ch1_end.y_pt > ch1_start.y_pt + 4.0,
                    "expected Chapter 1 title to wrap across lines for style={style:?}: {toc_lines:#?}"
                );
                assert!(
                    ch2_line.min_x_pt > part_line.min_x_pt + 6.0,
                    "expected level-2 chapter ({:.1}pt) to indent past level-1 part ({:.1}pt) for style={style:?}",
                    ch2_line.min_x_pt,
                    part_line.min_x_pt
                );
                assert!(
                    (ch1_start.min_x_pt - ch2_line.min_x_pt).abs() < 1.5
                        && (ch1_end.min_x_pt - ch2_line.min_x_pt).abs() < 1.5,
                    "expected wrapped Chapter 1 lines to share level-2 indent ({:.1}, {:.1}, {:.1}) for style={style:?}",
                    ch1_start.min_x_pt,
                    ch1_end.min_x_pt,
                    ch2_line.min_x_pt
                );
                assert!(
                    part_line.max_x_pt > page_w_pt * 0.7
                        && (part_line.max_x_pt - ch1_end.max_x_pt).abs() < 2.0
                        && (part_line.max_x_pt - ch2_line.max_x_pt).abs() < 2.0,
                    "expected TOC page numbers aligned at right edge ({:.1}, {:.1}, {:.1} on {:.1}pt page) for style={style:?}",
                    part_line.max_x_pt,
                    ch1_end.max_x_pt,
                    ch2_line.max_x_pt,
                    page_w_pt
                );
            } else {
                let part_line = toc_lines
                    .iter()
                    .find(|l| l.text.contains("الجزء"))
                    .unwrap_or_else(|| panic!("RTL TOC part line not found: {toc_lines:#?}"));
                let ch2_line = toc_lines
                    .iter()
                    .find(|l| l.text.contains("Chapter 2"))
                    .unwrap_or_else(|| panic!("RTL TOC Chapter 2 line not found: {toc_lines:#?}"));
                assert!(
                    ch2_line.max_x_pt < part_line.max_x_pt - 6.0,
                    "expected RTL level-2 chapter ({:.1}pt) to indent inward from level-1 part ({:.1}pt) for style={style:?}",
                    ch2_line.max_x_pt,
                    part_line.max_x_pt
                );
                assert!(
                    part_line.min_x_pt < page_w_pt * 0.3
                        && (part_line.min_x_pt - ch2_line.min_x_pt).abs() < 2.0,
                    "expected RTL TOC page numbers aligned at left end edge ({:.1}, {:.1} on {:.1}pt page) for style={style:?}",
                    part_line.min_x_pt,
                    ch2_line.min_x_pt,
                    page_w_pt
                );
            }

            // Compile full PDF bytes and inspect both extracted text and ToUnicode CMaps.
            let compiled = compile_book(
                &work,
                &book,
                &fonts,
                &AssetStore::default(),
                &ImpositionSpec::default(),
            )
            .expect("compile PDF with TOC");
            let pdf_doc = lopdf::Document::load_mem(&compiled.pdf_bytes).expect("parse PDF");
            let extracted = pdf_doc.extract_text(&[1]).unwrap_or_default();
            for forbidden in ['\u{2060}', '\u{202B}', '\u{202C}'] {
                assert!(
                    !extracted.contains(forbidden),
                    "PDF extracted TOC text contains U+{:04X} for rtl={rtl} style={style:?}: {extracted:?}",
                    forbidden as u32
                );
            }
            // Verify neither ToUnicode CMaps nor page 1 content-stream `/ActualText` emit
            // U+2060 (Word Joiner) or U+202B/U+202C (RLE/PDF bidi controls).
            let toc_page_id = *pdf_doc.get_pages().get(&1).expect("TOC page 1");
            let page1_content = pdf_doc.get_page_content(toc_page_id);
            let s = String::from_utf8_lossy(&page1_content);
            for hex in ["2060", "202B", "202b", "202C", "202c"] {
                assert!(
                    !s.contains(hex),
                    "TOC page 1 PDF content stream contains {hex} for rtl={rtl} style={style:?}"
                );
            }
            for obj in pdf_doc.objects.values() {
                if let lopdf::Object::Stream(st) = obj {
                    let raw = st
                        .decompressed_content()
                        .unwrap_or_else(|_| st.content.clone());
                    let text = String::from_utf8_lossy(&raw);
                    if text.contains("begincmap") {
                        assert!(
                            !text.contains("<2060>")
                                && !text.contains("<202B>")
                                && !text.contains("<202b>")
                                && !text.contains("<202C>")
                                && !text.contains("<202c>"),
                            "PDF ToUnicode CMap maps invisible control char for rtl={rtl} style={style:?}:\n{text}"
                        );
                    }
                }
            }
            // If `pdftotext` (poppler) is installed, verify its extracted text layer too.
            // (In RTL Arabic PDFs, poppler itself wraps Arabic words with synthetic U+202B/U+202C
            // during visual-to-logical reordering, while TOC page numbers and LTR text stay clean.)
            if let Some(raw_text) = common::pdftotext(&compiled.pdf_bytes, &["-raw"]) {
                assert!(
                    !raw_text.contains('\u{2060}'),
                    "pdftotext -raw contains U+2060 for rtl={rtl} style={style:?}: {raw_text:?}"
                );
                if !rtl {
                    assert!(
                        !raw_text.contains('\u{202B}') && !raw_text.contains('\u{202C}'),
                        "pdftotext -raw LTR contains bidi controls for style={style:?}: {raw_text:?}"
                    );
                } else {
                    let toc_page_raw = raw_text.split('\u{c}').next().unwrap_or("");
                    let ch2_page = diag
                        .chapters
                        .iter()
                        .find(|c| c.title.contains("Chapter 2"))
                        .expect("Chapter 2 diagnostic")
                        .start_page
                        .to_string();
                    // Some Poppler versions print the number on the line of its entry.
                    assert!(
                        toc_page_raw
                            .lines()
                            .any(|l| l.split_whitespace().next_back() == Some(ch2_page.as_str())),
                        "expected bare TOC page number {ch2_page:?} with no bidi/WJ wrapper in RTL pdftotext -raw:\n{toc_page_raw:?}"
                    );
                }
            }
            if let Some(layout_text) = common::pdftotext(&compiled.pdf_bytes, &[]) {
                assert!(
                    !layout_text.contains('\u{2060}'),
                    "pdftotext contains U+2060 for rtl={rtl} style={style:?}: {layout_text:?}"
                );
                if !rtl {
                    assert!(
                        !layout_text.contains('\u{202B}') && !layout_text.contains('\u{202C}'),
                        "pdftotext LTR contains bidi controls for style={style:?}: {layout_text:?}"
                    );
                }
            }

            // Verify clickable link annotations exist on the TOC page (one per outline entry).
            let toc_dict = pdf_doc.get_dictionary(toc_page_id).unwrap();
            let annots = toc_dict
                .get(b"Annots")
                .ok()
                .and_then(|o| match o {
                    lopdf::Object::Reference(r) => pdf_doc.get_object(*r).ok()?.as_array().ok(),
                    lopdf::Object::Array(a) => Some(a),
                    _ => None,
                })
                .expect("TOC page must carry clickable /Annots links");
            assert!(
                annots.len() >= 3,
                "expected >=3 clickable TOC links (Part + 2 Chapters) for rtl={rtl} style={style:?}, got {}",
                annots.len()
            );

            // Verify RTL vs LTR horizontal ordering of entry body vs page number on Chapter 2.
            let ch2_line = toc_lines
                .iter()
                .find(|l| l.text.contains("Chapter 2"))
                .expect("Chapter 2 TOC entry line");
            let page_num_str = diag
                .chapters
                .iter()
                .find(|c| c.title.contains("Chapter 2"))
                .expect("Chapter 2 diagnostic")
                .start_page
                .to_string();
            assert!(
                ch2_line.text.contains(&page_num_str),
                "expected Chapter 2 page number {page_num_str} on TOC line, got {:?}",
                ch2_line.text
            );
            // Collect exact X and baseline Y positions of "Chapter 2" and its page number.
            let mut title_pos: Option<(f64, f64)> = None;
            let mut num_pos: Option<(f64, f64)> = None;
            fn walk_items(
                frame: &typst::layout::Frame,
                ox: f64,
                oy: f64,
                target_y: f64,
                page_num: &str,
                title_pos: &mut Option<(f64, f64)>,
                num_pos: &mut Option<(f64, f64)>,
            ) {
                for (pos, item) in frame.items() {
                    let x = ox + pos.x.to_pt();
                    let y = oy + pos.y.to_pt();
                    match item {
                        typst::layout::FrameItem::Group(g) => {
                            walk_items(&g.frame, x, y, target_y, page_num, title_pos, num_pos);
                        }
                        typst::layout::FrameItem::Text(t) if (y - target_y).abs() < 4.0 => {
                            let s = t.text.as_str().trim();
                            if s.contains("Chapter") {
                                *title_pos = Some((x, y));
                            } else if s == page_num {
                                *num_pos = Some((x, y));
                            }
                        }
                        _ => {}
                    }
                }
            }
            walk_items(
                &doc.pages()[0].frame,
                0.0,
                0.0,
                ch2_line.y_pt,
                &page_num_str,
                &mut title_pos,
                &mut num_pos,
            );
            let ((tx, ty), (nx, ny)) = (
                title_pos.expect("Chapter 2 title position"),
                num_pos.expect("Chapter 2 page number position"),
            );
            assert!(
                (ty - ny).abs() <= 0.5,
                "TOC title baseline ({ty:.2}pt) and page number baseline ({ny:.2}pt) drifted for rtl={rtl} style={style:?}"
            );
            if rtl {
                assert!(
                    nx < tx,
                    "RTL TOC must place page number ({nx:.1}pt) left of title ({tx:.1}pt) for style={style:?}"
                );
            } else {
                assert!(
                    tx < nx,
                    "LTR TOC must place title ({tx:.1}pt) left of page number ({nx:.1}pt) for style={style:?}"
                );
            }
        }
    }
}

#[test]
fn stranded_lines_follow_the_printed_paragraph_with_or_without_front_pages() {
    use quire_core::diagnostics::BreakIssueKind;
    use quire_core::model::Project;

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let (mut widow, mut orphan, mut early, mut clipped) = (false, false, false, false);
    for (leading, tracking) in [(0.0, 0.0), (1.5, 0.025)] {
        let blocks = (0..7 * 18)
            .map(|i| {
                Block::paragraph(vec![Inline::Text(format!(
                    "Leaf {i:04} was read. {}Here ends a manuscript about leaf {i:04}.",
                    "The binders arranged sheets carefully before pressing the books. "
                        .repeat(1 + i * 5 % 7),
                ))])
            })
            .collect::<Vec<_>>();
        // Identical paragraphs rule out finding a source by searching for the quoted text.
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(7),
                kind: NodeKind::Chapter,
                title: "The bindery".into(),
                blocks: blocks.iter().chain(&blocks).cloned().collect(),
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let mut book = Project::from_work(work.clone()).volumes.remove(0);
        book.layout.widow_orphan_control = false;
        let spacing = book.layout.chapter_overrides.entry(NodeId(7)).or_default();
        spacing.leading_delta_pt = leading;
        spacing.tracking_em = tracking;
        let mut findings = Vec::new();
        for title in [true, false] {
            book.layout.include_title_page = title;
            let (doc, diag, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &BTreeMap::new(),
                &book.imposition,
            )
            .unwrap();
            let start = diag.chapters[0].start_page;
            let mut relative = Vec::new();
            for issue in diag.widows_and_orphans {
                let lines = common::extract_frame_lines(
                    &doc.pages()[issue.page - 1].frame,
                    book.layout.margin_top_mm * MM_TO_PT - 2.0,
                    (book.layout.trim_height_mm - book.layout.margin_bottom_mm) * MM_TO_PT + 2.0,
                );
                let line = match issue.kind {
                    BreakIssueKind::Widow => {
                        widow = true;
                        lines.first()
                    }
                    BreakIssueKind::Orphan => {
                        orphan = true;
                        lines.last()
                    }
                }
                .unwrap();
                let size = doc.pages()[issue.page - 1].frame.size();
                let (page_w, page_h) = (size.x.to_pt(), size.y.to_pt());
                let bounds = issue.bounds.expect("a stranded line has a printed extent");
                let (top, bottom) = (bounds.top * page_h, (bounds.top + bounds.height) * page_h);
                assert!((bounds.left * page_w - line.min_x_pt).abs() < 0.01);
                assert!(((bounds.left + bounds.width) * page_w - line.max_x_pt).abs() < 0.01);
                assert!(
                    top < line.y_pt - book.layout.font_size_pt * 0.5 && bottom > line.y_pt,
                    "{bounds:?} must hold the letters standing on {line:?}"
                );
                // One line only: no neighbouring baseline falls inside.
                assert!(
                    lines
                        .iter()
                        .filter(|l| (top..bottom).contains(&l.y_pt))
                        .count()
                        == 1
                );
                early |= issue.page <= 2;
                clipped |= issue.snippet.ends_with('…');
                assert!(
                    line.text
                        .trim()
                        .starts_with(issue.snippet.trim_end_matches('…'))
                );
                assert_eq!(issue.node_id, Some(NodeId(7)));
                let index = issue.block_index.expect("source of the printed line");
                let tag = format!("{:04}", index % blocks.len());
                assert!(line.text.contains(&tag), "{issue:?} on {line:?}");
                relative.push((issue.kind, issue.page - start, index));
            }
            assert!(relative.windows(2).all(|pair| pair[0].2 <= pair[1].2));
            assert!(relative.iter().any(|(_, _, index)| *index >= blocks.len()));
            if let Some((_, _, index)) = relative
                .iter()
                .find(|(kind, _, _)| *kind == BreakIssueKind::Widow)
                && !title
            {
                // End this chapter on the stranded line and open a sibling on
                // the same page. They share a title and identical paragraphs.
                let mut shared = work.clone();
                let mut sibling = shared.tree[0].clone();
                sibling.id = NodeId(9);
                shared.tree[0].blocks.truncate(index + 1);
                shared.tree.push(sibling);
                book.node_ids.push(NodeId(9));
                book.layout.chapter_start = ChapterStart::SamePage;
                let (_, overlap, _) = compile_document_with_library(
                    &shared,
                    &book,
                    &fonts,
                    &library,
                    &AssetStore::default(),
                    &BTreeMap::new(),
                    &book.imposition,
                )
                .unwrap();
                let page = overlap.chapters[0].end_page;
                assert_eq!(overlap.chapters[1].start_page, page);
                assert!(
                    overlap.widows_and_orphans.iter().any(|w| w.page == page
                        && w.kind == BreakIssueKind::Widow
                        && w.node_id == Some(NodeId(7))
                        && w.block_index == Some(*index)),
                    "{:?}",
                    overlap.widows_and_orphans
                );
            }
            findings.push(relative);
        }
        assert_eq!(findings[0], findings[1]);
    }
    assert!(widow && orphan && early && clipped);
}

#[test]
fn text_health_warnings_follow_the_physical_books_print_selection() {
    use quire_core::diagnostics::WarningDetail;

    let work = Work {
        tree: (1..=2)
            .map(|id| LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: format!("Part {id}"),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Here we wait,she said.".into(),
                )])],
                children: vec![],
            })
            .collect(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let targets = |session: &mut quire_core::session::QuireSession| {
        session
            .compile_and_inspect(1)
            .unwrap()
            .structured_warnings
            .iter()
            .filter_map(|w| match &w.detail {
                Some(WarningDetail::MissingSpace {
                    node_id,
                    block_index,
                    sample,
                }) => {
                    assert_eq!(sample, "wait,she");
                    Some((*node_id, *block_index))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(targets(&mut session), [(1, 0), (2, 0)]);
    session
        .set_nodes_excluded(vec![NodeId(1)], true, None)
        .unwrap();
    assert_eq!(targets(&mut session), [(2, 0)]);
    session.undo().unwrap();
    assert_eq!(targets(&mut session), [(1, 0), (2, 0)]);
}
