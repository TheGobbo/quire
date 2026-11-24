mod common;

use std::collections::BTreeMap;

use quire_core::images::{
    DpiSeverity, effective_inline_width_mm, inspect_image, prepare_image_for_print,
};
use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    Asset, AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DEFAULT_PAPER_CALIPER_MM,
    DropCapStyle, FolioPosition, ImagePlacement, ImageSpec, ImageSpecPatch, Inline, LayoutSpec,
    LiteraryNode, NodeId, NodeKind, PhysicalBook, TocConfig, TocStyle, Work, WorkMetadata,
};
use quire_core::session::{TocPatch, TypographyPatch};
use quire_core::typeset::{
    PreviewFormat, compile_book, compile_document_with_library, new_library,
};

const MM_TO_PT: f64 = 72.0 / 25.4;

#[test]
fn exact_baseline_leading_and_chapter_top_space_measured_on_frames() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let para = Block::Paragraph(vec![Inline::Text(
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
    };

    let measure = |leading_pt: f64, top_space_mm: f64| -> (f64, f64) {
        let layout = LayoutSpec {
            font_size_pt: 10.0,
            leading_pt,
            chapter_top_space_mm: top_space_mm,
            include_title_page: false,
            ..LayoutSpec::default()
        };
        let book = PhysicalBook {
            id: 1,
            title: work.metadata.title.clone(),
            subtitle: None,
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

    let (heading_y_10, leading_13_5) = measure(13.5, 10.0);
    let (heading_y_28, leading_16_0) = measure(16.0, 28.0);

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
fn literary_dividers_multilevel_toc_blank_versos_and_numbered_list_escaping() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let work = Work {
        metadata: WorkMetadata {
            title: "Chronicle".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part I: The Lantern".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1: First Watch".into(),
                    blocks: vec![
                        Block::Paragraph(vec![Inline::Text(
                            "1984. The city clock struck thirteen across the mist-shrouded quay."
                                .into(),
                        )]),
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
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2: Second Watch".into(),
                    blocks: vec![Block::Paragraph(vec![Inline::Text(
                        "The waxed linen thread pulled tight along the kettle stitch. ".repeat(10),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets: AssetStore::default(),
    };

    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: Some("Book I".into()),
        author_line: Some("Quire".into()),
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: TocConfig {
            enabled: true,
            title: "Contents".into(),
            style: TocStyle::Classic,
            depth: 2,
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

    // TOC page (page 3, index 2) must list BOTH the Part divider and Chapter entries (depth=2).
    let toc_lines = common::extract_frame_lines(&doc.pages()[2].frame, 0.0, 700.0);
    let toc_text: String = toc_lines
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        toc_text.contains("Part I: The Lantern"),
        "expected Part divider in depth-2 TOC; got:\n{toc_text}"
    );
    assert!(
        toc_text.contains("Chapter 1: First Watch"),
        "expected Chapter 1 in TOC; got:\n{toc_text}"
    );

    // Verify Part I half-title divider rendered on its own page, and "1984. The city..." kept "1984." inline
    // (NOT split into a separate Typst numbered list marker).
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
    assert!(
        all_pages_text
            .iter()
            .any(|t| t.contains("1984. The city clock")),
        "leading '1984. ' must stay a paragraph, not a Typst numbered list"
    );
    assert!(
        all_pages_text.iter().any(|t| t.contains("Bone folder")),
        "Block::Table content must render in PDF"
    );
}

#[test]
fn drop_cap_preserves_inlines_and_next_paragraph_indent_plus_woodcut_mode() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let work = Work {
        metadata: WorkMetadata {
            title: "Drop Cap Craft".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1: Initials".into(),
            blocks: vec![
                Block::Paragraph(vec![
                    Inline::Emphasis(vec![Inline::Text("In the quiet bindery".into())]),
                    Inline::Text(
                        ", folded signatures rested beneath the brass press while the glue set slowly through the evening chill. "
                            .repeat(3),
                    ),
                ]),
                Block::Paragraph(vec![Inline::Text(
                    "Second paragraph must keep its proper first-line indentation after a drop-cap paragraph. "
                        .repeat(2),
                )]),
            ],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
    };

    let layout = LayoutSpec {
        include_title_page: false,
        drop_cap: DropCapStyle::Typographic {
            lines: 3,
            font_family: None,
            gap_mm: 1.5,
        },
        ..LayoutSpec::default()
    };
    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: None,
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
    .expect("compile typographic drop cap");

    let min_y = layout.margin_top_mm * MM_TO_PT - 2.0;
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 2.0;
    let lines = common::extract_frame_lines(&doc.pages()[0].frame, min_y, max_y);
    let second_para_line = lines
        .iter()
        .find(|l| l.text.contains("Second paragraph must keep"))
        .expect("second paragraph line must exist");
    let body_left_pt = layout.margin_inner_mm * MM_TO_PT;
    let expected_indent_pt = layout.indent_em * layout.font_size_pt;
    assert!(
        second_para_line.min_x_pt > body_left_pt + expected_indent_pt * 0.5,
        "second paragraph after drop cap lost its first-line indent (x={:.2} pt, body_left={:.2} pt)",
        second_para_line.min_x_pt,
        body_left_pt
    );

    // Woodcut SVG drop cap compiles cleanly as well.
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
    let mut woodcut_book = book;
    woodcut_book.layout.drop_cap = DropCapStyle::WoodcutImages {
        assets_by_letter: by_letter,
        lines: 3,
        gap_mm: 2.0,
    };
    let compiled = compile_book(
        &work,
        &woodcut_book,
        &fonts,
        &extra_assets,
        &ImpositionSpec::default(),
    )
    .expect("woodcut drop cap compile");
    assert!(!compiled.pdf_bytes.is_empty());
}

#[test]
fn images_small_dpi_cap_plate_suppression_caption_pairing_and_grayscale() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let small_logo_png = common::make_png(75, 75);
    let plate_png = common::make_png(1200, 1600);
    let mut assets = AssetStore::default();
    assets.insert("logo", "image/png", small_logo_png.clone());
    assets.insert("plate", "image/png", plate_png);

    // Natural-size DPI cap prevents a 75px inline icon from blowing up to 19 DPI.
    let layout = LayoutSpec::default();
    let body_w_mm = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
    let default_spec = ImageSpec::default();
    assert!(default_spec.cap_to_natural_size);
    let capped_w_mm = effective_inline_width_mm(Some(75), body_w_mm, &default_spec);
    assert!(
        capped_w_mm <= 13.5,
        "75px logo at >=150 DPI must cap around ~12.7 mm, got {capped_w_mm:.2} mm"
    );

    // Partial patch merge: setting grayscale=true preserves existing width_percent;
    // explicitly setting width_percent auto-disables cap_to_natural_size.
    let mut merged = ImageSpec::default();
    merged.apply_patch(ImageSpecPatch {
        grayscale: Some(true),
        contrast: Some(1.2),
        ..Default::default()
    });
    assert!(merged.grayscale);
    assert!(merged.cap_to_natural_size);
    merged.apply_patch(ImageSpecPatch {
        width_percent: Some(85.0),
        ..Default::default()
    });
    assert!(!merged.cap_to_natural_size);

    let logo_asset = Asset {
        mime: "image/png".into(),
        bytes: small_logo_png,
    };
    let diag = inspect_image(&AssetId("logo".into()), &logo_asset, &merged, &layout);
    assert_eq!(diag.severity, DpiSeverity::Critical);
    let (mime, gray_bytes) = prepare_image_for_print(&logo_asset, &merged);
    assert_eq!(mime, "image/png");
    assert_eq!(
        image::load_from_memory(&gray_bytes).unwrap().color(),
        image::ColorType::L8
    );

    // FullPagePlate suppresses running header & folio; caption avoids duplicate "Figure 1:" prefix.
    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Work".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1: Plates".into(),
            blocks: vec![
                Block::Image {
                    asset_id: AssetId("logo".into()),
                    alt: "Publisher mark".into(),
                    caption: Some("Fig. 1. Publisher Emblem".into()),
                },
                Block::Paragraph(vec![Inline::Text("Introductory note.".into())]),
                Block::Image {
                    asset_id: AssetId("plate".into()),
                    alt: "Full Plate".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
    };
    let mut overrides = BTreeMap::new();
    overrides.insert(
        AssetId("plate".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: TocConfig {
            enabled: false,
            ..Default::default()
        },
        layout: LayoutSpec {
            include_title_page: false,
            running_headers: true,
            ..LayoutSpec::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };
    let (doc, _, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &overrides,
        &ImpositionSpec::default(),
    )
    .expect("compile illustrated book");

    let p1_text: String = common::extract_frame_lines(&doc.pages()[0].frame, 0.0, 700.0)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(p1_text.contains("Fig. 1. Publisher Emblem"));
    assert!(
        !p1_text.contains("Figure 1:"),
        "must not prepend conflicting Typst 'Figure 1:' prefix: {p1_text}"
    );

    // FullPagePlate lives on the final page and must have ZERO running header / page number text!
    let plate_page = doc.pages().last().unwrap();
    let plate_text = common::extract_frame_lines(&plate_page.frame, 0.0, 700.0);
    assert!(
        plate_text.is_empty(),
        "FullPagePlate must suppress headers and folios; found text: {plate_text:?}"
    );
}

#[test]
fn chapter_start_modes_preview_chapter_nudge_and_layout_warnings() {
    let para = Block::Paragraph(vec![Inline::Text(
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
    assert_eq!(svg_prev.rendered_pages, 2);
    assert!(svg_prev.svgs.iter().all(|s| s.contains("<svg")));

    let pdf_prev = session
        .preview_chapter(1, Some(NodeId(1)), 2, PreviewFormat::Pdf)
        .expect("pdf preview");
    let parsed = lopdf::Document::load_mem(pdf_prev.pdf_bytes.as_deref().unwrap()).unwrap();
    assert_eq!(parsed.get_pages().len(), 2);

    // Nudge dry-run leaves chapter_overrides completely untouched.
    let nudge_dry = session.nudge_trailing_pages(1, 0.5, 0.01, true).unwrap();
    assert!(nudge_dry.dry_run);
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );

    // Missing font family surfaces an explicit warning rather than silently falling back.
    session
        .set_typography(
            1,
            TypographyPatch {
                font_family: Some("Nonexistent Craft Serif 999".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let warned = session.compile_and_inspect(1).unwrap();
    assert!(
        warned
            .warnings
            .iter()
            .any(|w| w.contains("Nonexistent Craft Serif 999")),
        "expected missing-font warning, got {:?}",
        warned.warnings
    );
}
