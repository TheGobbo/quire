mod common;

use std::collections::BTreeMap;

use quire_core::images::{
    DpiSeverity, effective_inline_box_mm, effective_inline_width_mm, inspect_image,
    prepare_image_for_print,
};
use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    Asset, AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DEFAULT_PAPER_CALIPER_MM,
    DropCapStyle, FolioPosition, ImagePlacement, ImageSpec, ImageSpecPatch, Inline, LayoutSpec,
    LiteraryNode, NodeId, NodeKind, PageDirection, PhysicalBook, Project, SourceWritingMode,
    TextDirection, TocConfig, TocStyle, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, TocPatch, TypographyPatch};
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
        ..Default::default()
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
                            Block::Paragraph(vec![
                                Inline::Text("1984. The city clock struck thirteen with H".into()),
                                Inline::Subscript("2".into()),
                                Inline::Text("O mist".into()),
                                Inline::Footnote(vec![Inline::Text(
                                    "Archival note from the bindery ledger.".into(),
                                )]),
                                Inline::Text(" across the quay.".into()),
                            ]),
                            Block::List {
                                ordered: true,
                                items: vec![
                                    vec![Inline::Text("Fold sheets cleanly".into())],
                                    vec![Inline::Text("Sew linen signatures".into())],
                                ],
                            },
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
                    blocks: vec![Block::Paragraph(vec![Inline::Text(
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
        ..Default::default()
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

    // Transparent RGBA PNG converted to grayscale MUST composite over white paper (255), NOT black (0).
    let rgba_asset = Asset {
        mime: "image/png".into(),
        bytes: common::make_rgba_png(16, 16),
    };
    let (_, rgba_gray_bytes) = prepare_image_for_print(
        &rgba_asset,
        &ImageSpec {
            grayscale: true,
            ..Default::default()
        },
    );
    let rgba_gray = image::load_from_memory(&rgba_gray_bytes)
        .unwrap()
        .to_luma8();
    assert_eq!(
        rgba_gray.get_pixel(0, 0).0[0],
        255,
        "transparent corner must composite onto white paper, not black toner"
    );
    assert!(rgba_gray.get_pixel(8, 8).0[0] < 40);

    // 1-channel grayscale image adjusted with contrast-only keeps compact ColorType::L8.
    let gray_asset = Asset {
        mime: "image/png".into(),
        bytes: common::make_gray_png(32, 32),
    };
    let (_, levels_bytes) = prepare_image_for_print(
        &gray_asset,
        &ImageSpec {
            grayscale: false,
            contrast: 1.25,
            ..Default::default()
        },
    );
    assert_eq!(
        image::load_from_memory(&levels_bytes).unwrap().color(),
        image::ColorType::L8
    );

    // Exact 150.0 DPI image (natural-size capped) must classify as Low, never Critical ("150 DPI < 150").
    let exact_150_asset = Asset {
        mime: "image/png".into(),
        bytes: common::make_png(450, 300),
    };
    let exact_diag = inspect_image(
        &AssetId("exact150".into()),
        &exact_150_asset,
        &ImageSpec::default(),
        &layout,
    );
    assert_eq!(exact_diag.effective_dpi, Some(150.0));
    assert_eq!(exact_diag.severity, DpiSeverity::Low);

    // Tall portrait inline image height must cap well within body height so it cannot overlap folios.
    let body_h_mm = layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm;
    let (_, tall_h_mm) = effective_inline_box_mm(
        Some(800),
        Some(3200),
        body_w_mm,
        body_h_mm,
        &ImageSpec {
            cap_to_natural_size: false,
            width_percent: 100.0,
            ..Default::default()
        },
        true,
    );
    assert!(
        tall_h_mm.unwrap() <= body_h_mm * 0.75,
        "tall portrait inline image must stay capped safely above bottom folio"
    );

    // FullPagePlate suppresses running header & folio; caption avoids duplicate "Figure 1:" prefix;
    // requesting grayscale on a vector SVG emits an explicit warning.
    assets.insert(
        "diagram-svg",
        "image/svg+xml",
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="red"/></svg>"#
            .to_vec(),
    );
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
                Block::Image {
                    asset_id: AssetId("diagram-svg".into()),
                    alt: "SVG Diagram".into(),
                    caption: None,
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
        ..Default::default()
    };
    let mut overrides = BTreeMap::new();
    overrides.insert(
        AssetId("plate".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    overrides.insert(
        AssetId("diagram-svg".into()),
        ImageSpec {
            grayscale: true,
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
    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &overrides,
        &ImpositionSpec::default(),
    )
    .expect("compile illustrated book");
    assert!(
        diag.warnings
            .iter()
            .any(|w| w.contains("diagram-svg") && w.contains("ignores grayscale")),
        "expected SVG grayscale warning, got {:?}",
        diag.warnings
    );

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
                Block::Paragraph(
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
                    blocks: vec![Block::Paragraph(vec![Inline::Text(
                        "Body text with untranslatable CJK 漢字 and fleuron ❦.".into(),
                    )])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "Index".into(),
                blocks: vec![Block::List {
                    ordered: false,
                    items: vec![
                        vec![Inline::Text("Binding, 14, 22".into())],
                        vec![Inline::Text("Headbands, 41-44".into())],
                        vec![Inline::Text("Linen thread, 88.".into())],
                    ],
                }],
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
        warned
            .warnings
            .iter()
            .any(|w| w.contains("inner gutter margin") && w.contains("narrow")),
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
fn rtl_arabic_mirrored_folios_sync_warnings_and_japanese_ruby_layout() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    for extra in [
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Bold.ttf",
        "/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc",
    ] {
        if let Ok(bytes) = std::fs::read(extra) {
            fonts.add_font_bytes(bytes);
        }
    }
    let library = new_library();

    // 1. Arabic RTL work auto-initializes both layout & imposition to right-bound RTL,
    //    mirrors spine/outer margins and TopOuter folios, and keeps page_direction synced.
    let ar_para = Block::Paragraph(vec![Inline::Text(
        "كان يا ما كان في قديم الزمان حكاية طويلة عن الكتب والمكتبات (ISBN 978-1-2345) وتجليد الملازم الورقية بدقة وعناية فائقة. "
            .repeat(6),
    )]);
    let ar_work = Work {
        metadata: WorkMetadata {
            title: "ألف ليلة وليلة".into(),
            authors: vec!["مؤلف تراثي".into()],
            language: Some("ar".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الليلة الأولى".into(),
            blocks: (0..10).map(|_| ar_para.clone()).collect(),
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        source_page_direction: None,
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        detected_language: None,
        import_warnings: Vec::new(),
    };

    let ar_proj = Project::from_work(ar_work.clone());
    assert_eq!(ar_proj.volumes[0].layout.text_direction, TextDirection::Rtl);
    assert_eq!(ar_proj.volumes[0].layout.page_direction, PageDirection::Rtl);
    assert_eq!(
        ar_proj.volumes[0].imposition.page_direction,
        PageDirection::Rtl
    );

    let mut ar_book = ar_proj.volumes[0].clone();
    ar_book.layout.include_title_page = false;
    ar_book.layout.folio_position = FolioPosition::TopOuter;
    ar_book.layout.running_headers = true;
    ar_book.layout.margin_inner_mm = 22.0;
    ar_book.layout.margin_outer_mm = 10.0;

    let (ar_doc, ar_diag, _) = compile_document_with_library(
        &ar_work,
        &ar_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ar_book.imposition,
    )
    .expect("compile Arabic RTL book");
    assert!(
        ar_diag.total_pages >= 3,
        "expected >=3 Arabic pages, got {}",
        ar_diag.total_pages
    );
    let trim_w_pt = ar_book.layout.trim_width_mm * MM_TO_PT;
    // Page 2 (even, index 1): right-bound even page has outer edge on RIGHT, so TopOuter folio "2" sits on RIGHT!
    let p2_header = common::extract_frame_lines(
        &ar_doc.pages()[1].frame,
        0.0,
        ar_book.layout.margin_top_mm * MM_TO_PT,
    );
    let p2_text: String = p2_header
        .iter()
        .map(|l| l.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        p2_text.contains('2'),
        "expected folio 2 in header: {p2_header:?}"
    );
    let mut p2_spans = Vec::new();
    for line in &p2_header {
        if line.text.contains('2') {
            p2_spans.push((line.min_x_pt, line.max_x_pt));
        }
    }
    assert!(
        p2_spans.iter().any(|(_, max_x)| *max_x > trim_w_pt * 0.75),
        "RTL even page TopOuter folio must sit near physical RIGHT edge; got {p2_header:?}"
    );
    // Page 3 (odd, index 2): right-bound odd page has outer edge on LEFT and inner spine on RIGHT!
    let p3_body = common::extract_frame_lines(
        &ar_doc.pages()[2].frame,
        ar_book.layout.margin_top_mm * MM_TO_PT - 2.0,
        (ar_book.layout.trim_height_mm - ar_book.layout.margin_bottom_mm) * MM_TO_PT + 2.0,
    );
    assert!(!p3_body.is_empty());
    let expected_right_edge = trim_w_pt - ar_book.layout.margin_inner_mm * MM_TO_PT;
    let max_body_x = p3_body.iter().map(|l| l.max_x_pt).fold(0.0f64, f64::max);
    assert!(
        (max_body_x - expected_right_edge).abs() <= 4.0,
        "RTL odd page spine gutter (22mm) must sit on physical RIGHT (expected ~{expected_right_edge:.1}pt, got {max_body_x:.1}pt)"
    );
    let p3_header = common::extract_frame_lines(
        &ar_doc.pages()[2].frame,
        0.0,
        ar_book.layout.margin_top_mm * MM_TO_PT,
    );
    assert!(
        p3_header
            .iter()
            .any(|l| l.text.contains('3') && l.min_x_pt < trim_w_pt * 0.25),
        "RTL odd page TopOuter folio '3' must sit near physical LEFT edge; got {p3_header:?}"
    );

    // Switching page_direction via set_typography syncs imposition AND warns on RTL text + LTR binding;
    // switching back via set_imposition syncs layout.page_direction!
    let mut session = common::make_session(ar_work, true).expect("session");
    let after_typo = session
        .set_typography(
            1,
            TypographyPatch {
                page_direction: Some(PageDirection::Ltr),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after_typo.layout.page_direction, PageDirection::Ltr);
    assert_eq!(after_typo.imposition.page_direction, PageDirection::Ltr);
    let mismatch_diag = session.compile_and_inspect(1).unwrap();
    assert!(
        mismatch_diag
            .warnings
            .iter()
            .any(|w| w.contains("text_direction is 'rtl' while page_direction is 'ltr'")),
        "expected RTL/LTR mismatch warning, got {:?}",
        mismatch_diag.warnings
    );
    let after_imp = session
        .set_imposition(
            1,
            ImpositionPatch {
                page_direction: Some(PageDirection::Rtl),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(after_imp.layout.page_direction, PageDirection::Rtl);
    assert_eq!(after_imp.imposition.page_direction, PageDirection::Rtl);

    // 2. Japanese Inline::Ruby renders furigana cleanly above base text with zero fallback parens.
    let ruby_inline = Inline::Ruby {
        base: "吾輩".into(),
        annotation: "わがはい".into(),
    };
    let mut plain = String::new();
    ruby_inline.plain_text(&mut plain);
    assert_eq!(plain, "吾輩");

    let ja_work = Work {
        metadata: WorkMetadata {
            title: "吾輩は猫である".into(),
            authors: vec!["夏目漱石".into()],
            language: Some("ja".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "一".into(),
            blocks: vec![Block::Paragraph(vec![
                ruby_inline,
                Inline::Text("は猫である。名前はまだ無い。".into()),
            ])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut ja_book = Project::from_work(ja_work.clone()).volumes[0].clone();
    ja_book.layout.include_title_page = false;
    let (ja_doc, _, _) = compile_document_with_library(
        &ja_work,
        &ja_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ja_book.imposition,
    )
    .expect("compile Japanese ruby document");
    let ja_lines = common::extract_frame_lines(&ja_doc.pages()[0].frame, 0.0, 700.0);
    let rt_line = ja_lines.iter().find(|l| l.text.contains("わがはい"));
    let base_line = ja_lines.iter().find(|l| l.text.contains("吾輩"));
    if let (Some(rt), Some(base)) = (rt_line, base_line) {
        assert!(
            rt.y_pt < base.y_pt,
            "furigana must sit physically above base text (rt_y={:.2}, base_y={:.2})",
            rt.y_pt,
            base.y_pt
        );
    } else {
        panic!("expected both ruby annotation and base kanji on frame: {ja_lines:?}");
    }
}
