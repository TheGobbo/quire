mod common;

use std::collections::BTreeMap;

use quire_core::images::{
    DpiSeverity, effective_inline_box_mm, effective_inline_width_mm, inspect_image,
    prepare_image_for_print,
};
use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    Asset, AssetId, AssetStore, Block, ChapterHeadingStyle, ChapterStart, DEFAULT_PAPER_CALIPER_MM,
    DropCapStyle, ImagePlacement, ImageSpec, ImageSpecPatch, Inline, LayoutSpec, LiteraryNode,
    MM_TO_PT, NodeId, NodeKind, PageDirection, PageNumberPosition, PhysicalBook, Project,
    SourceWritingMode, TextAlign, TextDirection, TocConfig, TocStyle, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, TocPatch, TypographyPatch};
use quire_core::typeset::{
    PreviewFormat, compile_book, compile_document_with_library, new_library,
};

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
                            Block::paragraph(vec![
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
                Block::paragraph(vec![
                    Inline::Emphasis(vec![Inline::Text("In the quiet bindery".into())]),
                    Inline::Text(
                        ", folded signatures rested beneath the brass press while the glue set slowly through the evening chill. "
                            .repeat(3),
                    ),
                ]),
                Block::paragraph(vec![Inline::Text(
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

    // Partial patch merge: setting grayscale=true preserves existing width_percent, and
    // setting width_percent leaves cap_to_natural_size alone.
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
    assert!(merged.cap_to_natural_size);

    let logo_asset = Asset {
        mime: "image/png".into(),
        bytes: small_logo_png,
    };
    let diag = inspect_image(&AssetId("logo".into()), &logo_asset, &merged, &layout);
    assert_eq!(diag.effective_dpi, Some(150.0));
    assert_eq!(diag.severity, DpiSeverity::Low);
    merged.apply_patch(ImageSpecPatch {
        cap_to_natural_size: Some(false),
        ..Default::default()
    });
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
    let exact_note = exact_diag.note.as_deref().unwrap_or_default();
    assert!(
        exact_note.contains("200+ DPI recommended") && !exact_note.contains("300 DPI"),
        "DPI note must match classify_dpi's 200 DPI threshold: {exact_note}"
    );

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
                Block::paragraph(vec![Inline::Text("Introductory note.".into())]),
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
    let ar_para = Block::paragraph(vec![Inline::Text(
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
    ar_book.layout.page_number_position = PageNumberPosition::TopOuter;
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
            blocks: vec![Block::paragraph(vec![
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

#[test]
fn stress_run_regressions_recto_parity_warnings_arabic_dropcap_hebrew_and_delta_undo() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    for extra in [
        "/usr/share/fonts/truetype/noto/NotoNaskhArabic-Regular.ttf",
        "/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf",
    ] {
        if let Ok(bytes) = std::fs::read(extra) {
            fonts.add_font_bytes(bytes);
        }
    }
    let library = new_library();

    // 1. F3b-TH-01: Ornamental heading + tight trim + tall opening image MUST keep Chapter 2
    //    on an ODD recto page (never stranding #v(14mm) on a blank odd page and pushing heading to even verso!).
    let tall_png = common::make_png(600, 900);
    let mut assets = AssetStore::default();
    assets.insert("OEBPS/tall.png", "image/png", tall_png);
    let recto_work = Work {
        metadata: WorkMetadata {
            title: "Recto Parity Test".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening chapter prose on page 3.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2: Tall Opening Plate".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: AssetId("OEBPS/tall.png".into()),
                        alt: "Tall figure".into(),
                        caption: None,
                    },
                    Block::paragraph(vec![Inline::Text(
                        "Body prose following the tall opening illustration.".into(),
                    )]),
                ],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };
    let mut recto_book = Project::from_work(recto_work.clone()).volumes[0].clone();
    recto_book.layout.trim_width_mm = 125.0;
    recto_book.layout.trim_height_mm = 176.0;
    recto_book.layout.margin_top_mm = 15.0;
    recto_book.layout.margin_bottom_mm = 15.0;
    recto_book.layout.font_size_pt = 12.0;
    recto_book.layout.leading_pt = 16.0;
    recto_book.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
    recto_book.layout.chapter_start = ChapterStart::Recto;

    let (_, recto_diag, _) = compile_document_with_library(
        &recto_work,
        &recto_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &recto_book.imposition,
    )
    .expect("compile tall-image recto test");
    let ch2 = recto_diag
        .chapters
        .iter()
        .find(|c| c.node_id == NodeId(2))
        .expect("chapter 2 range");
    assert_eq!(
        ch2.start_page % 2,
        1,
        "Chapter 2 with tall opening image MUST start on an ODD recto page, got page {}",
        ch2.start_page
    );
    assert!(
        recto_diag.blank_verso_pages.iter().all(|&p| p % 2 == 0),
        "blank_verso_pages must never contain an odd recto page: {:?}",
        recto_diag.blank_verso_pages
    );

    // 2. D1a-2-01 / D1a-2-02 / F1b-ILL-04 / D1a-2-03: Missing-glyph scan covers title, author,
    //    TOC title, and image caption_override, while ignoring unused scene_break_glyph.
    let mut glyph_assets = AssetStore::default();
    glyph_assets.insert("OEBPS/pic.png", "image/png", common::make_png(200, 200));
    let glyph_work = Work {
        metadata: WorkMetadata {
            title: "བོད Title".into(),    // Tibetan (uncovered in Liberation Serif)
            authors: vec!["ខ្មែរ".into()], // Khmer
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Plain ASCII body text.".into())]),
                Block::Image {
                    asset_id: AssetId("OEBPS/pic.png".into()),
                    alt: "Pic".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets: glyph_assets,
        ..Default::default()
    };
    let mut glyph_book = Project::from_work(glyph_work.clone()).volumes[0].clone();
    glyph_book.toc.enabled = true;
    glyph_book.toc.title = "ᏣᎳᎩ".into(); // Cherokee in TOC title
    let mut glyph_ov = BTreeMap::new();
    glyph_ov.insert(
        AssetId("OEBPS/pic.png".into()),
        ImageSpec {
            caption_override: Some("Caption 🦊".into()),
            ..Default::default()
        },
    );
    let (_, glyph_diag, _) = compile_document_with_library(
        &glyph_work,
        &glyph_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &glyph_ov,
        &glyph_book.imposition,
    )
    .expect("compile glyph-scan work");
    let miss_warn = glyph_diag
        .warnings
        .iter()
        .find(|w| w.contains("no glyph in loaded fonts"))
        .expect("must warn on uncovered title/author/toc/caption_override glyphs");
    assert!(
        miss_warn.contains("U+0F56"),
        "expected Tibetan title glyph in {miss_warn}"
    );

    // Unused scene_break_glyph with Tibetan characters must NOT warn when no SceneBreak block exists!
    let clean_work = Work {
        metadata: WorkMetadata {
            title: "Clean Book".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Plain text only.".into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut sb_book = Project::from_work(clean_work.clone()).volumes[0].clone();
    sb_book.layout.scene_break_glyph = "བོད".into();
    let (_, sb_diag, _) = compile_document_with_library(
        &clean_work,
        &sb_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &sb_book.imposition,
    )
    .unwrap();
    assert!(
        !sb_diag
            .warnings
            .iter()
            .any(|w| w.contains("no glyph in loaded fonts")),
        "unused scene_break_glyph must not emit false glyph warning: {:?}",
        sb_diag.warnings
    );

    // 3. E0-01: Arabic drop cap is skipped with warning; F1a-01: RTL on Latin warns; F2a-01: indent_em=0 has 0 false widows.
    let ar_work = Work {
        metadata: WorkMetadata {
            title: "عربي".into(),
            language: Some("ar".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الأول".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "كان يا ما كان في قديم الزمان حكاية طويلة جدا عن الكتب.".into(),
            )])],
            children: Vec::new(),
        }],
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        ..Default::default()
    };
    let mut ar_book = Project::from_work(ar_work.clone()).volumes[0].clone();
    ar_book.layout.drop_cap = DropCapStyle::Typographic {
        font_family: None,
        lines: 3,
        gap_mm: 2.0,
    };
    let (_, ar_diag, _) = compile_document_with_library(
        &ar_work,
        &ar_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ar_book.imposition,
    )
    .unwrap();
    assert!(
        ar_diag
            .warnings
            .iter()
            .any(|w| w.contains("drop_cap skipped") && w.contains("cursive-joining")),
        "expected Arabic drop_cap skip warning, got {:?}",
        ar_diag.warnings
    );

    // RTL on Latin body text warns explicitly (F1a-01).
    let latin_work = Work {
        metadata: WorkMetadata {
            title: "Latin Book".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "This is an English paragraph with well over fifty Latin letters to test script mismatch detection."
                    .into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let mut rtl_latin_book = Project::from_work(latin_work.clone()).volumes[0].clone();
    rtl_latin_book.layout.text_direction = TextDirection::Rtl;
    rtl_latin_book.layout.page_direction = PageDirection::Rtl;
    let (_, rtl_latin_diag, _) = compile_document_with_library(
        &latin_work,
        &rtl_latin_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &rtl_latin_book.imposition,
    )
    .unwrap();
    assert!(
        rtl_latin_diag
            .warnings
            .iter()
            .any(|w| w.contains("predominantly left-to-right script")),
        "expected RTL-on-Latin script mismatch warning, got {:?}",
        rtl_latin_diag.warnings
    );

    // 4. E0-05: Raw Hebrew acronym `צה"ל` does NOT get curled into `”` by Typst smartquotes.
    let he_work = Work {
        metadata: WorkMetadata {
            title: "עברית".into(),
            language: Some("he".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "פרק".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "צה\"ל ור' יוסף".into(),
            )])],
            children: Vec::new(),
        }],
        source_writing_mode: Some(SourceWritingMode::HorizontalRtl),
        ..Default::default()
    };
    let mut he_book = Project::from_work(he_work.clone()).volumes[0].clone();
    he_book.layout.include_title_page = false;
    let (he_doc, _, _) = compile_document_with_library(
        &he_work,
        &he_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &he_book.imposition,
    )
    .unwrap();
    let he_text: String = common::extract_frame_lines(&he_doc.pages()[0].frame, 0.0, 700.0)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        !he_text.contains('\u{201D}') && !he_text.contains('\u{2019}'),
        "Hebrew acronym/geresh must not become curly quotes in Typst output: {he_text:?}"
    );

    // 5. G1a-ZH-01 (CJK/Thai word counts), F1c-01 (chapter_count vs node_count), E2c-01 (dynamic CJK hint),
    //    and G3b-01 (delta undo/redo across meta + single-node edits).
    let cjk_work = Work {
        metadata: WorkMetadata {
            title: "紅樓夢".into(),
            language: Some("zh".into()),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "序".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "滿紙荒唐言一把辛酸淚都云作者痴誰解其中味此開卷第一回也作者自云因曾歷過一番夢幻之後故將真事隱去".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "第一回".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "甄士隱夢幻識通靈賈雨村風塵懷閨秀".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    assert!(
        cjk_work.total_words() >= 15,
        "CJK word count must estimate ~2 chars/word, got {}",
        cjk_work.total_words()
    );
    let mut sess = common::make_session(cjk_work, true).unwrap();
    let st_ltr = sess.inspect_structure(0, 10).unwrap();
    assert_eq!(st_ltr.chapter_count, 1);
    assert_eq!(st_ltr.volumes[0].chapter_count, 1);
    assert_eq!(st_ltr.volumes[0].node_count, 2);
    assert!(
        st_ltr
            .warnings
            .iter()
            .any(|w| w.contains("defaulting to horizontal left-bound")),
        "expected CJK LTR hint when left-bound: {:?}",
        st_ltr.warnings
    );

    // Switching to page_direction: rtl clears the CJK LTR hint AND tests delta undo/redo!
    sess.set_typography(
        1,
        TypographyPatch {
            page_direction: Some(PageDirection::Rtl),
            ..Default::default()
        },
    )
    .unwrap();
    let st_rtl = sess.inspect_structure(0, 10).unwrap();
    assert!(
        !st_rtl
            .warnings
            .iter()
            .any(|w| w.contains("defaulting to horizontal left-bound")),
        "CJK LTR hint must vanish once switched to rtl: {:?}",
        st_rtl.warnings
    );
    let vol_view = sess.get_volume_settings(1).unwrap();
    assert_eq!(vol_view.chapter_count, 1);
    assert_eq!(vol_view.node_count, 2);

    // Edit chapter 2 text, undo both text + typography, then redo both!
    let edit_res = sess
        .edit_block(NodeId(2), 0, "甄士隱夢幻識通靈。".into())
        .unwrap();
    assert!(edit_res.changed);
    assert_eq!(sess.undo_depth(), 2);
    // No-op edit_block must NOT push undo or clear redo!
    sess.undo().unwrap();
    assert_eq!(sess.redo_depth(), 1);
    let noop = sess
        .edit_block(NodeId(2), 0, "甄士隱夢幻識通靈賈雨村風塵懷閨秀".into())
        .unwrap();
    assert!(!noop.changed);
    assert_eq!(sess.redo_depth(), 1, "no-op edit must preserve redo stack");
    sess.redo().unwrap();
    assert_eq!(
        sess.read_chapter(NodeId(2), 0, 10).unwrap().blocks[0].text,
        "甄士隱夢幻識通靈。"
    );
    sess.undo().unwrap();
    sess.undo().unwrap();
    assert_eq!(
        sess.get_volume_settings(1).unwrap().layout.page_direction,
        PageDirection::Ltr
    );

    // 6. F2a-01 / F2c-01 (indent_em = 0.0 -> 0 false widows), F3b-JA2-02 (same_page shared page
    //    not flagged in short_trailing_pages), F1b-ILL-01/03 (paired caption + height-budget clamping),
    //    and B3b-01 (legacy LTR archive of RTL book warns in inspect_structure).
    let long_para = Block::paragraph(vec![Inline::Text(
        "The bookbinder folded crisp rag paper carefully along the grain, pressing each signature flat with a bone folder before sewing on linen tapes. "
            .repeat(6),
    )]);
    let flow_work = Work {
        metadata: WorkMetadata {
            title: "Flow & Captions".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                    long_para.clone(),
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![long_para.clone(), long_para],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let mut flow_book = Project::from_work(flow_work.clone()).volumes[0].clone();
    flow_book.layout.include_title_page = false;
    flow_book.layout.indent_em = 0.0;
    flow_book.layout.chapter_start = ChapterStart::SamePage;
    let (_, flow_diag, _) = compile_document_with_library(
        &flow_work,
        &flow_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &flow_book.imposition,
    )
    .unwrap();
    assert!(
        flow_diag.widows_and_orphans.is_empty(),
        "indent_em = 0.0 must not emit false widows: {:?}",
        flow_diag.widows_and_orphans
    );
    assert!(
        !flow_diag
            .short_trailing_pages
            .iter()
            .any(|s| s.node_id == NodeId(1)),
        "chapter 1 sharing its end page with chapter 2 under same_page must not be flagged short: {:?}",
        flow_diag.short_trailing_pages
    );

    // F1b-ILL-01 / F1b-ILL-03: Tall portrait image paired with a following "Fig. 1." caption
    // uses the captioned height budget and reports clamping when width_percent is height-limited.
    let mut tall_cap_assets = AssetStore::default();
    tall_cap_assets.insert(
        "OEBPS/tall_fig.png",
        "image/png",
        common::make_png(400, 1200),
    );
    let tall_cap_work = Work {
        metadata: WorkMetadata {
            title: "Illustrated".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: AssetId("OEBPS/tall_fig.png".into()),
                    alt: "Tall figure".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("Fig. 1. Tall portrait diagram.".into())]),
            ],
            children: Vec::new(),
        }],
        assets: tall_cap_assets,
        ..Default::default()
    };
    let mut tall_cap_sess = common::make_session(tall_cap_work, true).unwrap();
    tall_cap_sess
        .configure_image(
            AssetId("OEBPS/tall_fig.png".into()),
            quire_core::model::ImageSpecPatch {
                width_percent: Some(100.0),
                cap_to_natural_size: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    let img_diags = tall_cap_sess.inspect_images(1).unwrap();
    assert!(
        img_diags[0]
            .note
            .as_deref()
            .is_some_and(|n| n.contains("clamped") && n.contains("page height budget")),
        "expected height-budget clamp note on tall 100%-width image with paired caption: {:?}",
        img_diags[0]
    );
    assert!(
        img_diags[0].effective_dpi.is_some_and(|dpi| dpi > 220.0),
        "paired Fig. 1. caption must tighten height budget so effective DPI matches compile_book (~234 DPI, not ~206 uncaptioned): {:?}",
        img_diags[0]
    );

    // B3b-01: Legacy pre-RTL archive of an Arabic book loaded with ltr/ltr warns in inspect_structure.
    let mut legacy_ar_proj = Project::from_work(ar_work);
    legacy_ar_proj.volumes[0].layout.text_direction = TextDirection::Ltr;
    legacy_ar_proj.volumes[0].layout.page_direction = PageDirection::Ltr;
    legacy_ar_proj.volumes[0].imposition.page_direction = PageDirection::Ltr;
    let legacy_bytes = quire_core::archive::export_project_archive(&legacy_ar_proj).unwrap();
    let mut legacy_sess = quire_core::session::QuireSession::new();
    let legacy_report = legacy_sess.load_project_archive(&legacy_bytes).unwrap();
    assert!(
        legacy_report
            .warnings
            .iter()
            .any(|w| w.contains("is right-to-left") && w.contains("older archive")),
        "expected legacy RTL archive warning in inspect_structure, got {:?}",
        legacy_report.warnings
    );
}

#[test]
fn sliding_window_preview_keep_with_next_and_compile_limit_override() {
    use quire_core::session::TypographyPatch;
    use quire_core::typeset::PreviewFormat;

    // Long chapter spanning 8+ pages + a second excluded boilerplate chapter.
    let long_para = Block::paragraph(vec![Inline::Text(
        "Craft bookbinding combines careful typographic rhythm with durable sewn signatures that open flat on the reading table. "
            .repeat(6),
    )]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Bindery Craft".into(),
            authors: vec!["Master Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter I".into(),
                blocks: (0..26).map(|_| long_para.clone()).collect(),
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "About the Publisher".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Published by the Press.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    // Assign only Chapter I to Vol 1 so Node 2 is excluded from print.
    session
        .set_physical_splits(vec![quire_core::structure::PhysicalSplitSpec {
            title: "Bindery Craft".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        }])
        .unwrap();

    // 1. Sliding-window preview: window 0 (pages 1..=3) vs window 1 (pages 4..=6).
    let w0 = session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 0, false, PreviewFormat::Svg)
        .expect("window 0");
    assert_eq!(w0.page_offset, 0);
    assert_eq!(w0.rendered_pages, 3);
    assert!(w0.total_chapter_pages >= 6);
    assert!(w0.truncated);

    let w1 = session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 3, false, PreviewFormat::Svg)
        .expect("window 1");
    assert_eq!(w1.page_offset, 3);
    assert_eq!(w1.rendered_pages, 3);
    assert_ne!(
        w0.svgs[0], w1.svgs[0],
        "second window must render later pages"
    );

    // 2. Excluded chapter can be previewed when allow_unassigned = true (rejected when false).
    assert!(
        session
            .preview_chapter_window(1, Some(NodeId(2)), 2, 0, false, PreviewFormat::Svg)
            .is_err()
    );
    let ex_prev = session
        .preview_chapter_window(1, Some(NodeId(2)), 2, 0, true, PreviewFormat::Svg)
        .expect("preview excluded chapter");
    assert_eq!(ex_prev.node_id, NodeId(2));
    assert_eq!(ex_prev.rendered_pages, 1);

    // 3. Per-block keep_with_next compiles cleanly and remaps indices when an earlier block is deleted.
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![2, 5]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("set keep_with_next_blocks");
    let view = session.get_volume_settings(1).unwrap();
    let kept = view.layout.keep_with_next_blocks.get(&NodeId(1)).unwrap();
    assert!(kept.contains(&2) && kept.contains(&5));

    // Delete block 1 -> indices shift down to [1, 4].
    session.delete_block(NodeId(1), 1).unwrap();
    let view_after = session.get_volume_settings(1).unwrap();
    let kept_after = view_after
        .layout
        .keep_with_next_blocks
        .get(&NodeId(1))
        .unwrap();
    assert!(kept_after.contains(&1) && kept_after.contains(&4));

    // Uncompiled single-page & 1-sheet test print work directly from chapter preview.
    let test_1p = session
        .export_test_print_pdf(1, Some(NodeId(1)), 2, false)
        .expect("uncompiled 1-page test print");
    assert_eq!(
        lopdf::Document::load_mem(&test_1p)
            .unwrap()
            .get_pages()
            .len(),
        1
    );
    let test_sheet = session
        .export_test_print_pdf(1, Some(NodeId(1)), 2, true)
        .expect("uncompiled 1-sheet imposed test print");
    assert_eq!(
        lopdf::Document::load_mem(&test_sheet)
            .unwrap()
            .get_pages()
            .len(),
        2
    );

    // 4. Single-volume compile limit override setter round-trip + M9 floor + unlimited compile.
    assert_eq!(session.max_compile_pages_override(), None);
    session.set_max_compile_pages_override(Some(200));
    let (eff_words, eff_pages) = session.effective_compile_limits_info();
    assert!(
        eff_pages >= 1_500 && eff_words >= 450_000,
        "M9: finite override below profile default must never lower Balanced limits (got {eff_pages} pp / {eff_words} words)"
    );
    session.set_max_compile_pages_override(Some(0));
    assert_eq!(session.max_compile_pages_override(), Some(0));
    assert_eq!(
        session.effective_compile_limits_info(),
        (usize::MAX, usize::MAX)
    );
    let diag = session
        .compile_and_inspect(1)
        .expect("compile with unlimited override");
    assert!(diag.total_pages >= 6);

    // 5. H1: Single-page test print of a compiled Typst book prunes ALL other /Page objects
    //    (must strip catalog /Names -> /Dests so Typst chapter labels don't pull the full book in).
    let compiled_1p = session
        .export_test_print_pdf(1, None, 2, false)
        .expect("compiled 1-page test print");
    let compiled_1p_doc = lopdf::Document::load_mem(&compiled_1p).unwrap();
    let total_page_objs = compiled_1p_doc
        .objects
        .values()
        .filter(|obj| {
            obj.as_dict()
                .ok()
                .and_then(|d| d.get(b"Type").ok())
                .and_then(|t| t.as_name().ok())
                == Some(b"Page")
        })
        .count();
    assert_eq!(
        total_page_objs, 1,
        "H1: single-page test print must contain exactly 1 /Page object after pruning, got {total_page_objs}"
    );

    // 6. H3 & M6: Explicit node_id takes precedence over compiled_cache even for excluded chapters.
    let ex_1p = session
        .export_test_print_pdf(1, Some(NodeId(2)), 1, false)
        .expect("excluded chapter explicit test print");
    assert_eq!(
        lopdf::Document::load_mem(&ex_1p).unwrap().get_pages().len(),
        1
    );
    assert!(
        session
            .export_test_print_pdf(1, Some(NodeId(2)), 5, false)
            .is_err(),
        "H3/M6: page 5 of 1-page excluded Node 2 must error instead of reading compiled Vol 1 page 5"
    );

    // 7. M7: Invalid keep_with_next block index is rejected, and valid index emits `sticky: true`.
    let mut bad_kwn = BTreeMap::new();
    bad_kwn.insert(NodeId(1), Some(vec![99_999]));
    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    keep_with_next_blocks: bad_kwn,
                    ..Default::default()
                },
            )
            .is_err(),
        "M7: out-of-bounds keep_with_next index must be rejected"
    );
    let proj = session.project().unwrap();
    let vol_nodes: Vec<&LiteraryNode> = proj.volumes[0]
        .node_ids
        .iter()
        .filter_map(|&id| proj.work().unwrap().find_node(id))
        .collect();
    let generated_markup = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        &proj.volumes[0],
        &vol_nodes,
        &std::collections::HashMap::new(),
        &BTreeMap::new(),
    );
    assert!(
        generated_markup.contains("#block(sticky: true,"),
        "M7: generated Typst markup must emit #block(sticky: true, ...) for keep_with_next_blocks"
    );

    // 8. Codex #3: toggle_node_excluded preserves surviving volume's custom typography when an
    //    earlier 1-chapter volume becomes empty, and refuses to exclude the last printed chapter.
    session
        .set_physical_splits(vec![
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol One".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            quire_core::structure::PhysicalSplitSpec {
                title: "Vol Two".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    session
        .set_typography(
            2,
            TypographyPatch {
                font_size_pt: Some(13.5),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(session.toggle_node_excluded(NodeId(1)).unwrap());
    let surviving = session.get_volume_settings(1).unwrap();
    assert_eq!(surviving.title, "Vol Two");
    assert!(
        (surviving.layout.font_size_pt - 13.5).abs() < 1e-6,
        "surviving Vol Two must retain its own 13.5pt font size, got {}",
        surviving.layout.font_size_pt
    );
    assert!(
        session.toggle_node_excluded(NodeId(2)).is_err(),
        "cannot exclude the last remaining printed chapter in the book"
    );
    assert!(!session.toggle_node_excluded(NodeId(1)).unwrap());

    // 9. H2: Giant chapter (> 500 blocks) slides smoothly past the opening block cap.
    let giant_blocks: Vec<Block> = (0..620)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Giant chapter paragraph {i}: folding rag paper signatures with linen thread across the sewing frame."
            ))])
        })
        .collect();
    let giant_work = Work {
        metadata: WorkMetadata {
            title: "Giant Chapter Test".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Endless Chapter".into(),
            blocks: giant_blocks,
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let mut giant_session = common::make_session(giant_work, true).unwrap();
    let g_early = giant_session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 0, false, PreviewFormat::Svg)
        .expect("giant offset 0");
    let g_late = giant_session
        .preview_chapter_window(1, Some(NodeId(1)), 3, 32, false, PreviewFormat::Svg)
        .expect("giant offset 32");
    assert!(
        g_late.page_offset >= 30,
        "H2: giant chapter must advance past the 500-block opening cap (got offset {})",
        g_late.page_offset
    );
    assert_ne!(g_early.svgs[0], g_late.svgs[0]);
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
    assert_eq!(diag_art.special_pages.len(), 3);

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

/// Keep-with-next on an inline illustration: the session accepts the image index, the image block
/// is emitted `sticky: true` (also when the flag sits on a caption paragraph the image absorbs),
/// a full-page plate ignores it, and in the laid-out book a sticky image moves to the next page
/// with the paragraph that follows it instead of being stranded at the foot of the page.
#[test]
fn image_keep_with_next_is_sticky_and_moves_with_following_paragraph() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    // `filler` one-line paragraphs push the image down the page in steps of one line; the
    // paragraph after the image is a single unbreakable line, so at some offset it no longer
    // fits beneath the image.
    let build_work = |filler: usize, caption_as_paragraph: bool| -> Work {
        let mut assets = AssetStore::default();
        assets.insert("fig", "image/png", common::make_png(1200, 900));
        let mut blocks: Vec<Block> = (0..filler)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Filler line {i}."))]))
            .collect();
        if caption_as_paragraph {
            blocks.push(Block::Image {
                asset_id: AssetId("fig".into()),
                alt: "Figure".into(),
                caption: None,
            });
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Fig. 7. The sewing frame.".into(),
            )]));
        } else {
            blocks.push(Block::Image {
                asset_id: AssetId("fig".into()),
                alt: "Figure".into(),
                caption: Some("Fig. 7. The sewing frame.".into()),
            });
        }
        blocks.push(Block::paragraph(vec![Inline::Text("Aftermark.".into())]));
        Work {
            metadata: WorkMetadata {
                title: "Sticky Figures".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks,
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        }
    };

    // Pages (0-based) holding the caption line and the following paragraph.
    let placement = |work: &Work, kwn: Option<Vec<usize>>| -> (usize, usize) {
        let mut layout = LayoutSpec {
            include_title_page: false,
            ..LayoutSpec::default()
        };
        if let Some(idx) = kwn {
            layout
                .keep_with_next_blocks
                .insert(NodeId(1), idx.into_iter().collect());
        }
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
            layout,
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        let (doc, _, _) = compile_document_with_library(
            work,
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            &ImpositionSpec::default(),
        )
        .expect("compile illustrated chapter");
        let page_of = |needle: &str| {
            doc.pages()
                .iter()
                .position(|p| {
                    common::extract_frame_lines(&p.frame, 0.0, 10_000.0)
                        .iter()
                        .any(|l| l.text.contains(needle))
                })
                .unwrap_or_else(|| panic!("{needle} not laid out"))
        };
        (page_of("sewing frame"), page_of("Aftermark"))
    };

    for caption_as_paragraph in [false, true] {
        // Find an offset where, without the flag, the image ends a page and the next paragraph
        // starts the following one.
        let filler = (1..80)
            .find(|&n| {
                let (img, next) = placement(&build_work(n, caption_as_paragraph), None);
                img != next
            })
            .expect("some filler count strands the image at a page foot");
        let work = build_work(filler, caption_as_paragraph);
        // The image is block `filler`; a flag on the caption paragraph it absorbs still counts.
        let flagged = vec![filler + usize::from(caption_as_paragraph)];
        let (img_page, next_page) = placement(&work, Some(flagged.clone()));
        assert_eq!(
            img_page, next_page,
            "keep-with-next image (flag at {flagged:?}, caption paragraph: {caption_as_paragraph}) must share a page with the next paragraph"
        );
    }

    // Session validation accepts an image index; the emitted source marks only the flagged image.
    let mut session = common::make_session(build_work(2, true), true).unwrap();
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![2]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("keep_with_next accepts an image block");
    let proj = session.project().unwrap();
    let vol = proj.volume(1).unwrap();
    let nodes: Vec<&LiteraryNode> = vec![proj.work().unwrap().find_node(NodeId(1)).unwrap()];
    let mut prepared = std::collections::HashMap::new();
    prepared.insert(
        AssetId("fig".into()),
        quire_core::typeset::PreparedAsset {
            vpath: "/assets/fig.png".into(),
            width_px: Some(1200),
            height_px: Some(900),
            intrinsic_size: Some((1200.0, 900.0)),
        },
    );
    let src = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        vol,
        &nodes,
        &prepared,
        &BTreeMap::new(),
    );
    assert!(
        src.contains("#block(breakable: false, sticky: true, width: 100%, above: 3mm, below: 3mm)[#align(center)[\n  #box(height: auto)[#image(\"/assets/fig.png\""),
        "inline image with keep_with_next must emit sticky: true:\n{src}"
    );

    // The same flag on a full-page plate is ignored: the plate sits between its own page breaks.
    let mut plate_overrides = BTreeMap::new();
    plate_overrides.insert(
        AssetId("fig".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    let plate_src = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        vol,
        &nodes,
        &prepared,
        &plate_overrides,
    );
    assert!(
        plate_src.contains("<quire-plate>")
            && !plate_src.contains("#block(breakable: false, sticky: true"),
        "full-page plate must not be emitted sticky:\n{plate_src}"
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
        toc: Some(TocConfig {
            enabled: true,
            depth: 2,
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

    // Book 2 opens Volume 1 itself once Book 1 no longer holds any of it.
    assert!(session.toggle_node_excluded(NodeId(1)).unwrap());
    assert!(session.toggle_node_excluded(NodeId(2)).unwrap());
    let book2 = session.compile_and_inspect(1).unwrap();
    assert_eq!(
        dividers(&book2),
        vec![NodeId(10), NodeId(20)],
        "{:?}",
        book2.special_pages
    );
}

/// `caption_override`: `None` prints the source caption, a blank string hides it, any other text
/// replaces it. A paired "Fig. N" paragraph never prints next to the caption that replaced it.
#[test]
fn caption_override_replaces_or_hides_the_paired_source_caption() {
    let fig = AssetId("fig".into());
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(600, 400));
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: fig.clone(),
                    alt: "Plough".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("Fig. 2. The plough.".into())]),
                Block::paragraph(vec![Inline::Text("Body text.".into())]),
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();

    let typst_src = |session: &quire_core::session::QuireSession| {
        let proj = session.project().unwrap();
        let work = proj.work().unwrap();
        let nodes = vec![work.find_node(NodeId(1)).unwrap()];
        let prepared = std::collections::HashMap::from([(
            fig.clone(),
            quire_core::typeset::PreparedAsset {
                vpath: "/assets/fig.png".into(),
                width_px: Some(600),
                height_px: Some(400),
                intrinsic_size: Some((600.0, 400.0)),
            },
        )]);
        quire_core::typeset::generate_typst_source(
            work,
            proj.volume(1).unwrap(),
            &nodes,
            &prepared,
            &proj.image_overrides,
        )
    };
    let set_override = |session: &mut quire_core::session::QuireSession, value: &str| {
        session
            .configure_image(
                fig.clone(),
                ImageSpecPatch {
                    caption_override: Some(Some(value.into())),
                    ..Default::default()
                },
            )
            .unwrap();
    };
    let image_caption = |session: &quire_core::session::QuireSession| {
        session.read_chapter(NodeId(1), 0, 10).unwrap().blocks[0]
            .caption
            .clone()
    };

    let diag = &session.inspect_images(1).unwrap()[0];
    assert_eq!(diag.source_caption.as_deref(), Some("Fig. 2. The plough."));
    assert_eq!(typst_src(&session).matches("The plough.").count(), 1);
    // The paired paragraph is listed as block 1, so the image block does not repeat it.
    assert_eq!(image_caption(&session), None);

    set_override(&mut session, "The heavy plough.");
    let src = typst_src(&session);
    assert!(src.contains("The heavy plough."), "{src}");
    assert!(
        !src.contains("Fig. 2."),
        "the replaced paired caption must not print as a paragraph:\n{src}"
    );
    assert!(src.contains("Body text."));
    assert_eq!(
        image_caption(&session).as_deref(),
        Some("The heavy plough.")
    );
    let diag = &session.inspect_images(1).unwrap()[0];
    assert_eq!(diag.source_caption.as_deref(), Some("Fig. 2. The plough."));

    set_override(&mut session, "");
    let src = typst_src(&session);
    assert!(
        !src.contains("plough") && !src.contains("#v(1.8mm)"),
        "a blank override hides the caption:\n{src}"
    );
    assert!(src.contains("Body text."));
    assert_eq!(image_caption(&session), None);
}

/// A blank `caption_override` also hides an image's own caption, and frees its height budget.
#[test]
fn blank_caption_override_hides_an_inline_source_caption() {
    let fig = AssetId("fig".into());
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(400, 1200));
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Image {
                asset_id: fig.clone(),
                alt: String::new(),
                caption: Some("Plate IV. The bindery.".into()),
            }],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();
    let captioned = session.inspect_images(1).unwrap()[0].clone();
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
            .caption
            .as_deref(),
        Some("Plate IV. The bindery.")
    );

    session
        .configure_image(
            fig.clone(),
            ImageSpecPatch {
                caption_override: Some(Some(" ".into())),
                width_percent: Some(100.0),
                ..Default::default()
            },
        )
        .unwrap();
    let hidden = session.inspect_images(1).unwrap()[0].clone();
    assert_eq!(
        hidden.source_caption.as_deref(),
        Some("Plate IV. The bindery.")
    );
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0].caption,
        None
    );

    session
        .configure_image(
            fig,
            ImageSpecPatch {
                caption_override: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let restored = session.inspect_images(1).unwrap()[0].clone();
    assert!(
        hidden.effective_dpi.unwrap() < restored.effective_dpi.unwrap(),
        "an uncaptioned tall image gets the larger height budget: {hidden:?} vs {restored:?}"
    );
    assert_eq!(captioned.effective_dpi, restored.effective_dpi);
}

/// Typst prints straight quotes, apostrophes, and dot runs exactly as the text model holds them.
/// Only Smart Typography curls them, and the laid-out text then matches `read_chapter`.
#[test]
fn typst_prints_quotes_and_dot_runs_exactly_as_the_text_model_holds_them() {
    let Some(mut fonts) = common::load_test_font() else {
        return;
    };
    if let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/noto/NotoSerifHebrew-Regular.ttf") {
        fonts.add_font_bytes(bytes);
    }
    let library = new_library();
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(600, 400));
    let work = Work {
        metadata: WorkMetadata {
            title: "Author's Note".into(),
            authors: vec!["Binder".into()],
            language: Some("en".into()),
            identifier: None,
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "\"quoted\" wait...".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text(
                    "The '90s were rock 'n' roll, wait...".into(),
                )]),
                Block::paragraph(vec![Inline::Text("צה\"ל ור' יוסף".into())]),
                Block::Image {
                    asset_id: AssetId("fig".into()),
                    alt: String::new(),
                    caption: Some("Author's \"quoted\" note...".into()),
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();

    let laid_out = |session: &quire_core::session::QuireSession| -> String {
        let project = session.project().unwrap();
        let work = project.work().unwrap();
        let book = project.volume(1).unwrap();
        let (doc, _, _) = compile_document_with_library(
            work,
            book,
            &fonts,
            &library,
            &AssetStore::default(),
            &project.image_overrides,
            &book.imposition,
        )
        .expect("compile quotes book");
        doc.pages()
            .iter()
            .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 10_000.0))
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Every string the model holds for this book, read back the way an editor sees it.
    let model_strings = |session: &quire_core::session::QuireSession| -> Vec<String> {
        let chapter = session.read_chapter(NodeId(1), 0, 10).unwrap();
        let mut out = vec![session.get_volume_settings(1).unwrap().title, chapter.title];
        for block in chapter.blocks {
            if block.kind == "image" {
                out.extend(block.caption);
            } else {
                out.push(block.text);
            }
        }
        out
    };

    let raw = laid_out(&session);
    for curly in ['\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2026}'] {
        assert!(
            !raw.contains(curly),
            "Typst must not inject {curly:?} into unsmartened text:\n{raw}"
        );
    }
    let raw_model = model_strings(&session);
    assert_eq!(raw_model.len(), 5, "{raw_model:?}");
    for s in &raw_model {
        assert!(
            raw.contains(s.as_str()),
            "{s:?} must print verbatim:\n{raw}"
        );
    }

    session.apply_smart_typography(None, false).unwrap();
    let smart = laid_out(&session);
    let smart_model = model_strings(&session);
    for s in &smart_model {
        assert!(
            smart.contains(s.as_str()),
            "{s:?} must print verbatim:\n{smart}"
        );
    }
    for expected in [
        "\u{2019}90s",
        "\u{2019}n\u{2019}",
        "Author\u{2019}s \u{201C}quoted\u{201D} note\u{2026}",
        "\u{201C}quoted\u{201D} wait\u{2026}",
        "\u{05F4}",
        "\u{05F3}",
    ] {
        assert!(
            smart_model.iter().any(|s| s.contains(expected)),
            "Smart Typography must produce {expected:?}: {smart_model:?}"
        );
    }
}

/// A test print without `node_id` always counts from volume page 1, compiled or not, and a
/// chapter test print always counts from that chapter's page 1.
#[test]
fn test_print_page_does_not_depend_on_compile_cache_state() {
    let para = |text: &str| Block::paragraph(vec![Inline::Text(text.repeat(20))]);
    let work = Work {
        metadata: WorkMetadata {
            title: "Cache Parity".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![para("First chapter text on the opening page. ")],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![para("Second chapter text. ")],
                children: Vec::new(),
            },
        ],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    session
        .set_imposition(
            1,
            ImpositionPatch {
                creep_mm: Some(1.5),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .include_title_page
    );

    let prints = |session: &mut quire_core::session::QuireSession| -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        // Run the chapter print first so it is exercised before `None` warms the compile cache.
        for node in [Some(NodeId(1)), None] {
            for imposed in [false, true] {
                out.push(session.export_test_print_pdf(1, node, 1, imposed).unwrap());
            }
        }
        out
    };
    let page_count = |pdf: &[u8]| lopdf::Document::load_mem(pdf).unwrap().get_pages().len();

    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none()
    );
    let cold = prints(&mut session);
    let volume_pages = session.compile_and_inspect(1).unwrap().total_pages;
    let warm = prints(&mut session);

    let original = session.read_chapter(NodeId(2), 0, 1).unwrap().blocks[0]
        .text
        .clone();
    session
        .edit_block(NodeId(2), 0, "Edited text.".into())
        .unwrap();
    session.edit_block(NodeId(2), 0, original).unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none(),
        "an edit invalidates the compile cache"
    );
    let cold_again = prints(&mut session);

    assert!(cold == warm, "a warm cache must not change any test print");
    assert!(
        cold == cold_again,
        "an invalidated cache must not change any test print"
    );
    let [chapter_page, chapter_sheet, volume_page, volume_sheet] = &cold[..] else {
        unreachable!()
    };
    assert_eq!(page_count(volume_page), 1);
    assert_eq!(page_count(chapter_page), 1);
    assert_eq!(page_count(volume_sheet), 2);
    assert_eq!(page_count(chapter_sheet), 2);
    assert_ne!(
        volume_page, chapter_page,
        "volume page 1 is the title page, not Chapter 1 page 1"
    );
    assert_ne!(volume_sheet, chapter_sheet);
    // Volume page 1 is in range for the volume, never bounded by Chapter 1's page count.
    assert!(
        session
            .export_test_print_pdf(1, None, volume_pages, false)
            .is_ok()
    );
}

#[test]
fn lowering_width_percent_keeps_natural_cap_and_never_lowers_dpi() {
    let layout = LayoutSpec::default();
    let body_w_mm = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
    let asset = Asset {
        mime: "image/png".into(),
        bytes: common::make_png(450, 300),
    };
    let id = AssetId("figure".into());
    let natural_pct = 450.0 / 150.0 * 25.4 / body_w_mm * 100.0;
    assert!(
        natural_pct < 85.0,
        "fixture must be capped at the default width"
    );

    let mut spec = ImageSpec::default();
    let start = inspect_image(&id, &asset, &spec, &layout);
    assert_eq!(start.effective_dpi, Some(150.0));
    let start_pct = start.effective_width_percent.expect("inline raster width");
    assert!(
        (start_pct - natural_pct).abs() < 0.11,
        "{start_pct} vs {natural_pct}"
    );

    let mut prev_dpi = start.effective_dpi.unwrap();
    for pct in (5..=100).rev().step_by(5).map(f64::from) {
        spec.apply_patch(ImageSpecPatch {
            width_percent: Some(pct),
            ..Default::default()
        });
        assert!(
            spec.cap_to_natural_size,
            "width_percent {pct} cleared the cap"
        );
        let diag = inspect_image(&id, &asset, &spec, &layout);
        let dpi = diag.effective_dpi.unwrap();
        assert!(
            dpi >= 150.0,
            "capped image fell below 150 DPI at {pct}%: {dpi}"
        );
        if pct <= 85.0 {
            assert!(
                dpi >= prev_dpi,
                "DPI dropped from {prev_dpi} to {dpi} at {pct}%"
            );
            prev_dpi = dpi;
        }
        let eff = diag.effective_width_percent.unwrap();
        assert!(eff <= pct.min(natural_pct) + 0.11, "{eff} at {pct}%");
    }
    spec.apply_patch(ImageSpecPatch {
        width_percent: Some(40.0),
        ..Default::default()
    });
    let sharp = inspect_image(&id, &asset, &spec, &layout);
    assert!(
        sharp.effective_dpi.unwrap() > 200.0,
        "{:?}",
        sharp.effective_dpi
    );
    assert_eq!(sharp.severity, DpiSeverity::Ok);

    spec.apply_patch(ImageSpecPatch {
        width_percent: Some(100.0),
        cap_to_natural_size: Some(false),
        ..Default::default()
    });
    assert!(!spec.cap_to_natural_size);
    let uncapped = inspect_image(&id, &asset, &spec, &layout);
    assert!(uncapped.effective_dpi.unwrap() < 150.0);
    assert_eq!(uncapped.effective_width_percent, Some(100.0));
}

#[test]
fn layout_artwork_dpi_warnings_cover_every_role_before_and_after_compile() {
    use quire_core::images::ImageRole;
    use quire_core::session::ChapterOverridePatch;
    use quire_core::structure::PhysicalSplitSpec;

    let chapter = |id: u32, title: &str| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: title.into(),
        blocks: vec![
            Block::paragraph(vec![Inline::Text(
                "The binder trimmed the folded sheets and sewed each signature by hand. ".repeat(6),
            )]),
            Block::SceneBreak,
            Block::paragraph(vec![Inline::Text(
                "Afterwards the boards were glued and pressed overnight. ".repeat(4),
            )]),
        ],
        children: Vec::new(),
    };
    let part = |id: u32, title: &str, children: Vec<LiteraryNode>| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: title.into(),
        blocks: Vec::new(),
        children,
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Artwork".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![
            part(10, "Part A", vec![chapter(1, "One"), chapter(2, "Two")]),
            part(20, "Part B", vec![chapter(3, "Three"), chapter(4, "Four")]),
        ],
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
        include_toc: Some(false),
        toc: None,
    };
    session
        .set_physical_splits(vec![split("Book 1", &[1, 2, 3]), split("Book 2", &[4])])
        .unwrap();

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
    for (id, mime, bytes) in [
        ("page-lowres", "image/png", common::make_png(96, 96)),
        ("divider-lowres", "image/png", common::make_png(96, 96)),
        ("end-lowres", "image/png", common::make_png(96, 96)),
        ("orn-lowres", "image/png", common::make_png(40, 10)),
        ("cap-lowres", "image/png", common::make_png(20, 20)),
        ("cap-override", "image/png", common::make_png(16, 16)),
        ("cap-vector", "image/svg+xml", svg.to_vec()),
    ] {
        session.add_custom_asset(id, mime, bytes).unwrap();
    }
    let aid = |s: &str| AssetId(s.into());

    session
        .set_typography(
            1,
            TypographyPatch {
                include_title_page: Some(true),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(true),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(10), Some(aid("divider-lowres")))]),
                scene_break_asset: Some(Some(aid("orn-lowres"))),
                drop_cap: Some(DropCapStyle::WoodcutImages {
                    assets_by_letter: BTreeMap::from([
                        ('T', aid("cap-lowres")),
                        ('A', aid("cap-vector")),
                        ('B', aid("cap-lowres")),
                    ]),
                    lines: 3,
                    gap_mm: 2.0,
                }),
                chapter_overrides: BTreeMap::from([(
                    NodeId(2),
                    Some(ChapterOverridePatch {
                        drop_cap_asset: Some(Some(aid("cap-override"))),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap();

    let artwork = session.get_volume_settings(1).unwrap().artwork_diagnostics;
    let find = |role: ImageRole, asset: &str| {
        artwork
            .iter()
            .find(|d| d.role == role && d.asset_id.0 == asset)
            .unwrap_or_else(|| panic!("missing {role:?} {asset}: {artwork:#?}"))
    };
    let title = find(ImageRole::TitlePage, "page-lowres");
    assert_eq!(title.effective_dpi, Some(16.5));
    assert_eq!(title.severity, DpiSeverity::Critical);
    assert_eq!(title.placement, ImagePlacement::FullPagePlate);
    let title_note = title.note.as_deref().unwrap();
    assert!(!title_note.contains("width_percent"));
    assert!(
        title_note.contains("1166x1166 px (200+ DPI recommended)")
            && !title_note.contains("300 DPI"),
        "full-page artwork pixel advice must match 200 DPI: {title_note}"
    );
    let divider = find(ImageRole::DividerPage, "divider-lowres");
    assert_eq!(divider.node_id, Some(NodeId(10)));
    assert_eq!(divider.severity, DpiSeverity::Critical);
    assert_eq!(
        find(ImageRole::EndPage, "end-lowres").severity,
        DpiSeverity::Critical
    );
    let ornament = find(ImageRole::SceneBreak, "orn-lowres");
    assert_eq!(ornament.severity, DpiSeverity::Critical);
    assert!(
        ornament
            .note
            .as_deref()
            .unwrap()
            .contains("ornament height")
    );
    let woodcuts: Vec<_> = artwork
        .iter()
        .filter(|d| d.role == ImageRole::DropCap && d.asset_id.0 == "cap-lowres")
        .collect();
    assert_eq!(
        woodcuts.len(),
        1,
        "woodcut assets are listed once per asset"
    );
    assert_eq!(woodcuts[0].node_id, None);
    assert_eq!(woodcuts[0].severity, DpiSeverity::Critical);
    assert!(
        woodcuts[0]
            .note
            .as_deref()
            .unwrap()
            .contains("drop-cap lines")
    );
    let override_cap = find(ImageRole::DropCap, "cap-override");
    assert_eq!(override_cap.node_id, Some(NodeId(2)));
    assert_eq!(override_cap.severity, DpiSeverity::Critical);
    let vector = find(ImageRole::DropCap, "cap-vector");
    assert_eq!(vector.severity, DpiSeverity::Ok);
    assert_eq!(vector.effective_dpi, None);

    // Part B starts in Book 1, so Book 2 prints no divider for it; a disabled title page and
    // end page print no artwork either.
    session
        .set_typography(
            2,
            TypographyPatch {
                include_title_page: Some(false),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(false),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(20), Some(aid("divider-lowres")))]),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        session
            .get_volume_settings(2)
            .unwrap()
            .artwork_diagnostics
            .is_empty()
    );

    let key = |d: &quire_core::images::ImageDiagnostic| {
        (
            format!("{:?}", d.role),
            d.node_id,
            d.asset_id.0.clone(),
            d.effective_dpi.map(|v| (v * 10.0).round() as i64),
        )
    };
    let mut expected: Vec<_> = artwork
        .iter()
        .filter(|d| d.severity != DpiSeverity::Ok)
        .map(key)
        .collect();
    let compiled = session.compile_and_inspect(1).unwrap();
    let mut actual: Vec<_> = compiled
        .image_warnings
        .iter()
        .filter(|d| d.role != ImageRole::Illustration)
        .map(key)
        .collect();
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected);
    let compiled_2 = session.compile_and_inspect(2).unwrap();
    assert!(compiled_2.image_warnings.is_empty());
}

/// Each chapter fits on one page, so every start page is fixed by the break rules alone and the
/// pre-compile estimate must match the compiled book exactly: title page, recto TOC, divider
/// pages, a continued container that gets no divider, `chapter_start`, the recto end page with no
/// blank after it, and TOC depth filtering.
#[test]
fn volume_pagination_estimate_matches_compiled_breaks_dividers_and_toc() {
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::structure::{PhysicalSplitSpec, TocPreviewEntry, estimate_volume_pagination};

    let chapter = |id: u32| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "The clown smiled beneath the crimson moon. ".repeat(6),
        )])],
        children: Vec::new(),
    };
    let container =
        |id: u32, kind: NodeKind, title: &str, children: Vec<LiteraryNode>| LiteraryNode {
            id: NodeId(id),
            kind,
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
            container(
                10,
                NodeKind::Volume,
                "Volume 1: Clown",
                vec![
                    container(30, NodeKind::Part, "Part A", vec![chapter(1), chapter(2)]),
                    chapter(3),
                ],
            ),
            container(20, NodeKind::Volume, "Volume 2: Faceless", vec![chapter(4)]),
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
        toc: None,
    };
    session
        .set_physical_splits(vec![split("Book 1", &[1, 2]), split("Book 2", &[3, 4])])
        .unwrap();

    let comparable = |entries: &[TocPreviewEntry]| -> Vec<(NodeId, String, u8, usize, bool)> {
        entries
            .iter()
            .map(|e| (e.node_id, e.title.clone(), e.level, e.page, e.is_divider))
            .collect()
    };

    for (chapter_start, include_end_page, depth) in [
        (ChapterStart::Recto, false, 1),
        (ChapterStart::Recto, true, 2),
        (ChapterStart::NextPage, true, 3),
        (ChapterStart::NextPage, false, 2),
        (ChapterStart::SamePage, true, 2),
    ] {
        let case = format!("{chapter_start:?}, end page {include_end_page}, depth {depth}");
        for volume_id in [1, 2] {
            session
                .set_typography(
                    volume_id,
                    TypographyPatch {
                        chapter_start: Some(chapter_start),
                        include_end_page: Some(include_end_page),
                        toc: Some(TocPatch {
                            enabled: Some(true),
                            depth: Some(depth),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )
                .unwrap();
            let estimated = session.get_volume_settings(volume_id).unwrap();
            let summary = session.inspect_structure(0, 10).unwrap().volumes[volume_id as usize - 1]
                .estimated_pages;
            {
                let project = session.project().unwrap();
                let direct = estimate_volume_pagination(
                    project.work().unwrap(),
                    project.volume(volume_id).unwrap(),
                    1.0,
                    &project.containers_continued_in(volume_id),
                );
                assert_eq!(direct.estimated_pages, summary, "{case}");
                assert_eq!(direct.toc_preview, estimated.toc_preview, "{case}");
            }
            assert!(estimated.toc_preview.iter().all(|e| !e.exact), "{case}");
            assert!(
                estimated.toc_preview.iter().all(|e| e.level <= depth),
                "{case}: {:?}",
                estimated.toc_preview
            );

            let diag = session.compile_and_inspect(volume_id).unwrap();
            let compiled = session.get_volume_settings(volume_id).unwrap();
            assert!(compiled.toc_preview.iter().all(|e| e.exact), "{case}");
            assert_eq!(summary, diag.total_pages, "{case}, book {volume_id}");
            assert_eq!(
                comparable(&estimated.toc_preview),
                comparable(&compiled.toc_preview),
                "{case}, book {volume_id}"
            );

            if volume_id == 2 {
                // Book 2 continues Volume 1: no divider page, and its TOC entry points at the
                // page where Chapter 3 opens.
                assert!(
                    !diag
                        .special_pages
                        .iter()
                        .any(|p| p.kind == SpecialPageKind::DividerPage
                            && p.node_id == Some(NodeId(10))),
                    "{case}"
                );
                let continued_entry = compiled
                    .toc_preview
                    .iter()
                    .find(|e| e.node_id == NodeId(10))
                    .map(|e| e.page);
                let chapter_3_start = diag
                    .chapters
                    .iter()
                    .find(|c| c.node_id == NodeId(3))
                    .map(|c| c.start_page);
                assert_eq!(continued_entry, chapter_3_start, "{case}");
            }
        }
    }

    // Depth filtering: depth 1 lists only the outermost containers, depth 3 adds every chapter.
    let levels = |session: &mut quire_core::session::QuireSession, depth: u8| -> Vec<u8> {
        session
            .set_typography(
                1,
                TypographyPatch {
                    toc: Some(TocPatch {
                        depth: Some(depth),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .unwrap()
            .toc_preview
            .iter()
            .map(|e| e.level)
            .collect()
    };
    assert_eq!(levels(&mut session, 1), vec![1]);
    assert_eq!(levels(&mut session, 2), vec![1, 2]);
    assert_eq!(levels(&mut session, 3), vec![1, 2, 3, 3]);
}

/// A recto chapter start pads a blank verso after every chapter but the last: the last page of
/// a book is the last page of text, and an end page follows a recto break with no blank after it.
#[test]
fn volume_pagination_adds_no_blank_after_last_chapter_or_end_page() {
    use quire_core::structure::estimate_volume_pagination;

    let one_page_chapter = |id: u32| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![Block::paragraph(vec![Inline::Text("Short. ".repeat(20))])],
        children: Vec::new(),
    };
    let work = Work {
        tree: (1..=3).map(one_page_chapter).collect(),
        ..Default::default()
    };
    let estimate = |layout: LayoutSpec, toc_enabled: bool| {
        let book = PhysicalBook {
            id: 1,
            title: "Book".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2), NodeId(3)],
            toc: TocConfig {
                enabled: toc_enabled,
                ..Default::default()
            },
            layout,
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        let est = estimate_volume_pagination(&work, &book, 1.0, &Default::default());
        (
            est.estimated_pages,
            est.toc_preview.iter().map(|e| e.page).collect::<Vec<_>>(),
        )
    };
    let recto = LayoutSpec {
        chapter_start: ChapterStart::Recto,
        include_title_page: true,
        include_end_page: false,
        ..Default::default()
    };
    // Title 1, blank 2, chapters on 3, 5, 7 with blanks on 4 and 6; nothing after page 7.
    assert_eq!(estimate(recto.clone(), false), (7, vec![3, 5, 7]));
    // A recto TOC on 3 moves the chapters to 5, 7, 9.
    assert_eq!(estimate(recto.clone(), true), (9, vec![5, 7, 9]));
    // The end page takes the next recto after page 7 (blank 8): page 9, and the book ends there.
    let with_end = LayoutSpec {
        include_end_page: true,
        ..recto.clone()
    };
    assert_eq!(estimate(with_end, false), (9, vec![3, 5, 7]));
    let next_page = LayoutSpec {
        chapter_start: ChapterStart::NextPage,
        include_title_page: false,
        ..recto
    };
    assert_eq!(estimate(next_page, false), (3, vec![1, 2, 3]));
}

/// A truncated giant-chapter preview reports the chapter's raw page estimate as its total, with
/// no recto blank page added after it.
#[test]
fn truncated_chapter_preview_total_uses_raw_page_estimate() {
    use quire_core::structure::estimate_node_raw_pages;

    let make_chapter = |blocks: usize| LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "Giant".into(),
        blocks: (0..blocks)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Line {i} of the giant."))]))
            .collect(),
        children: Vec::new(),
    };
    let layout = LayoutSpec {
        chapter_start: ChapterStart::Recto,
        ..Default::default()
    };
    // Pick a block count past the preview budget whose raw estimate rounds up to an odd page
    // count, where the old recto padding would have added a phantom page.
    let (blocks, raw_pages) = (600..700)
        .map(|n| {
            (
                n,
                estimate_node_raw_pages(&make_chapter(n), &layout).ceil() as usize,
            )
        })
        .find(|(_, pages)| pages % 2 == 1)
        .expect("an odd raw page count");
    let work = Work {
        tree: vec![make_chapter(blocks)],
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let preview = session
        .preview_chapter(1, Some(NodeId(1)), 1, PreviewFormat::Svg)
        .unwrap();
    assert!(preview.truncated && preview.total_pages_estimated);
    assert_eq!(preview.total_chapter_pages, raw_pages);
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
            .expect("compile document with TOC");
            let non_glyph_warnings: Vec<&String> = diag
                .warnings
                .iter()
                .filter(|w| !w.contains("have no glyph in loaded fonts"))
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
            let run_pdftotext = |args: &[&str]| -> Option<String> {
                let mut child = std::process::Command::new("pdftotext")
                    .args(args)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .stderr(std::process::Stdio::piped())
                    .spawn()
                    .ok()?;
                use std::io::Write;
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(&compiled.pdf_bytes);
                }
                let out = child.wait_with_output().expect("wait pdftotext");
                assert!(
                    out.status.success(),
                    "pdftotext {args:?} failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                Some(String::from_utf8_lossy(&out.stdout).into_owned())
            };
            if let Some(raw_text) = run_pdftotext(&["-raw", "-", "-"]) {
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
                    assert!(
                        toc_page_raw.lines().any(|l| l.trim() == ch2_page),
                        "expected bare TOC page number {ch2_page:?} with no bidi/WJ wrapper in RTL pdftotext -raw:\n{toc_page_raw:?}"
                    );
                }
            }
            if let Some(layout_text) = run_pdftotext(&["-", "-"]) {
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
fn replace_book_asset_updates_dpi_invalidates_cache_and_roundtrips_undo_redo() {
    use quire_core::command::{CoreCommand, CoreOutput, ReplaceBookAssetCommand};
    use quire_core::error::SessionError;
    use quire_core::images::DpiSeverity;

    let low_res_png = common::make_png(40, 30);
    let high_res_png = common::make_png(1200, 800);
    let other_png = common::make_png(400, 300);
    let svg_bytes =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='200' height='120'><rect width='200' height='120'/></svg>"
            .to_vec();

    let fig1 = AssetId("OEBPS/images/fig-1.jpg".into());
    let fig2 = AssetId("OEBPS/images/fig-2.png".into());

    let mut assets = AssetStore::default();
    assets.insert(fig1.0.clone(), "image/png", low_res_png.clone());
    assets.insert(fig2.0.clone(), "image/png", other_png.clone());

    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Edition".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Opening paragraph.".into())]),
                    Block::Image {
                        asset_id: fig1.clone(),
                        alt: "Figure 1".into(),
                        caption: None,
                    },
                    // Duplicate reference in same chapter must be deduplicated in used_in_node_ids.
                    Block::Image {
                        asset_id: fig1.clone(),
                        alt: "Figure 1 again".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![Block::Image {
                    asset_id: fig2.clone(),
                    alt: String::new(),
                    caption: None,
                }],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Chapter,
                title: "Chapter 3".into(),
                blocks: vec![Block::BlockQuote(vec![Block::Image {
                    asset_id: fig1.clone(),
                    alt: String::new(),
                    caption: None,
                }])],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };

    let before_imgs = session.inspect_images(1).unwrap();
    let before_fig1 = before_imgs.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(before_fig1.node_id, None);
    assert_eq!(before_fig1.used_in_node_ids, vec![NodeId(1), NodeId(3)]);
    assert_eq!(before_fig1.width_px, Some(40));
    assert_eq!(before_fig1.height_px, Some(30));
    assert_eq!(before_fig1.severity, DpiSeverity::Critical);
    let before_fig2 = before_imgs.iter().find(|d| d.asset_id == fig2).unwrap();
    assert_eq!(before_fig2.used_in_node_ids, vec![NodeId(2)]);

    // Populate compile cache, then verify replacement invalidates it.
    session.compile_and_inspect(1).unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_some()
    );

    // Replace with high-res PNG and empty mime hint: canonical MIME must sniff as image/png.
    let replaced = match session
        .execute(CoreCommand::ReplaceBookAsset(ReplaceBookAssetCommand {
            asset_id: fig1.clone(),
            mime: String::new(),
            bytes: high_res_png.clone(),
            volume_id: None,
        }))
        .unwrap()
    {
        CoreOutput::BookAssetReplaced(diag) => diag,
        _ => panic!("expected CoreOutput::BookAssetReplaced"),
    };
    assert_eq!(replaced.mime, "image/png");
    assert_eq!(replaced.width_px, Some(1200));
    assert_eq!(replaced.height_px, Some(800));
    assert_eq!(replaced.severity, DpiSeverity::Ok);
    assert!(replaced.effective_dpi.unwrap() >= 200.0);
    assert_eq!(replaced.used_in_node_ids, vec![NodeId(1), NodeId(3)]);
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none(),
        "replacing a book asset must invalidate compiled cache"
    );
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", high_res_png.as_slice()))
    );
    assert_eq!(
        session.get_asset(&fig2),
        Some(("image/png", other_png.as_slice()))
    );

    // Undo restores exact original bytes and DPI; Redo restores exact replacement.
    let undo_rep = session.undo().unwrap();
    assert_eq!(undo_rep.reverted_action, "replace_book_asset");
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", low_res_png.as_slice()))
    );
    let after_undo = session.inspect_images(1).unwrap();
    let undone_fig1 = after_undo.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(undone_fig1.width_px, Some(40));
    assert_eq!(undone_fig1.severity, DpiSeverity::Critical);

    let redo_rep = session.redo().unwrap();
    assert_eq!(redo_rep.reapplied_action, "replace_book_asset");
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", high_res_png.as_slice()))
    );
    let after_redo = session.inspect_images(1).unwrap();
    let redone_fig1 = after_redo.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(redone_fig1.width_px, Some(1200));
    assert_eq!(redone_fig1.severity, DpiSeverity::Ok);

    // SVG replacement sets canonical image/svg+xml and Ok severity with None DPI.
    let svg_diag = session
        .replace_book_asset(&fig1, "", svg_bytes.clone())
        .unwrap();
    assert_eq!(svg_diag.mime, "image/svg+xml");
    assert_eq!(svg_diag.severity, DpiSeverity::Ok);
    assert_eq!(svg_diag.effective_dpi, None);

    // Validation, sniffing, and missing-asset errors.
    // A valid PNG with a misleading `image/svg+xml` hint still sniffs cleanly as PNG.
    let misnamed_png = session
        .replace_book_asset(&fig1, "image/svg+xml", high_res_png.clone())
        .unwrap();
    assert_eq!(misnamed_png.mime, "image/png");
    // Truncated SVG without closing tag is rejected before compile, even without a MIME hint,
    // and reports an SVG error rather than a raster decode failure.
    let truncated_err = session
        .replace_book_asset(
            &fig1,
            "",
            b"<svg xmlns='http://www.w3.org/2000/svg'><rect".to_vec(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        truncated_err.contains("SVG"),
        "expected SVG error, got: {truncated_err}"
    );
    // Compile-breaking SVGs (0x0, negative size, undeclared XML entity, external linked hrefs)
    // must be refused upfront so they cannot poison `compile_book`.
    for (label, bad_svg) in [
        ("zero size", &b"<svg xmlns='http://www.w3.org/2000/svg' width='0' height='0'/>"[..]),
        (
            "negative size",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='-10' height='20'/>"[..],
        ),
        (
            "undeclared entity",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><text>&xxe;</text></svg>"[..],
        ),
        (
            "file href",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><image href='file:///etc/passwd' width='10' height='10'/></svg>"[..],
        ),
        (
            "http href",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><image href='https://example.com/a.png' width='10' height='10'/></svg>"[..],
        ),
        (
            "non-svg xml",
            &b"<html><body>not an svg</body></html>"[..],
        ),
    ] {
        let err = session
            .replace_book_asset(&fig1, "image/svg+xml", bad_svg.to_vec())
            .expect_err(&format!("{label} SVG must be rejected upfront"));
        assert!(
            matches!(err, SessionError::InvalidInput(_)),
            "{label}: expected InvalidInput, got {err:?}"
        );
        assert!(
            err.to_string().contains("SVG"),
            "{label}: expected SVG diagnostic, got {err}"
        );
    }
    assert!(matches!(
        session.replace_book_asset(&AssetId("missing.png".into()), "image/png", high_res_png),
        Err(SessionError::AssetNotFound(_))
    ));
    assert!(matches!(
        session.replace_book_asset(&fig1, "image/png", b"not-a-valid-image".to_vec()),
        Err(SessionError::InvalidInput(_))
    ));
    assert!(matches!(
        session.replace_book_asset(&fig1, "image/png", Vec::new()),
        Err(SessionError::InvalidInput(_))
    ));
}

#[test]
fn export_book_assets_zip_sanitizes_resolves_collisions_and_rejects_empty_books() {
    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::error::SessionError;
    use std::collections::BTreeSet;
    use std::io::{Cursor, Read};

    let png_a = common::make_png(40, 30);
    let png_b = common::make_png(50, 40);
    let png_c = common::make_png(60, 50);
    let svg_extra =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'></svg>".to_vec();

    let id_traversal = AssetId("../evil/../../fig-1.jpg".into());
    let id_collide_1 = AssetId("OEBPS/ch2/fig-1.png".into());
    let id_collide_case = AssetId("OEBPS/ch3/FIG-1.PNG".into());
    let id_unreferenced = AssetId("extras/ornament.svg".into());
    let id_win_reserved = AssetId("OEBPS/con.png".into());

    let mut assets = AssetStore::default();
    assets.insert(id_traversal.0.clone(), "image/png", png_a.clone());
    assets.insert(id_collide_1.0.clone(), "image/png", png_b.clone());
    assets.insert(id_collide_case.0.clone(), "image/png", png_c.clone());
    assets.insert(
        id_unreferenced.0.clone(),
        "image/svg+xml",
        svg_extra.clone(),
    );
    assets.insert(id_win_reserved.0.clone(), "image/png", png_a.clone());

    let work = Work {
        metadata: WorkMetadata {
            title: "ZIP Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: id_traversal,
                    alt: String::new(),
                    caption: None,
                },
                Block::Image {
                    asset_id: id_collide_1,
                    alt: String::new(),
                    caption: None,
                },
                Block::Image {
                    asset_id: id_collide_case,
                    alt: String::new(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, false) else {
        return;
    };
    let (zip_bytes, asset_count) = match session.execute(CoreCommand::ExportBookAssetsZip).unwrap()
    {
        CoreOutput::BookAssetsZip {
            zip_bytes,
            asset_count,
        } => (zip_bytes, asset_count),
        _ => panic!("expected CoreOutput::BookAssetsZip"),
    };
    assert_eq!(asset_count, 5);

    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).expect("valid zip");
    assert_eq!(archive.len(), 5);
    let mut lower_names = BTreeSet::new();
    let mut payloads = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        assert_eq!(entry.compression(), zip::CompressionMethod::Stored);
        assert!(!name.starts_with('/'), "must be relative: {name}");
        assert!(!name.contains(".."), "must not traverse: {name}");
        assert!(
            !name.contains('/') && !name.contains('\\'),
            "basename only: {name}"
        );
        assert!(
            lower_names.insert(name.to_ascii_lowercase()),
            "case-insensitive collision: {name}"
        );
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        payloads.push((name, buf));
    }
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "fig-1.png" && *b == png_a)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "fig-1_2.png" && *b == png_b)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "FIG-1_3.png" && *b == png_c)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "ornament.svg" && *b == svg_extra)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "con_img.png" && *b == png_a)
    );

    // Book with zero illustrations rejects export cleanly.
    let empty_work = Work {
        metadata: WorkMetadata {
            title: "Text Only".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("No pictures.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(empty_session) = common::make_session(empty_work, false) else {
        return;
    };
    let err = empty_session.export_book_assets_zip().unwrap_err();
    assert!(
        matches!(err, SessionError::InvalidInput(ref msg) if msg.contains("no illustrations to export")),
        "expected empty-illustrations InvalidInput, got: {err:?}"
    );
}

#[test]
fn framed_image_geometry_invariants_hold_for_fit_rotation_zoom_and_offset() {
    use quire_core::images::compute_framed_geometry;
    use quire_core::model::{ImageRotation, PageArtworkFit};

    // Wide 2:1 landscape image inside A5 portrait (148 x 210 mm):
    // Cover fills 210 mm tall -> 420 mm wide; offset_x = -1..+1 stays gapless across [0, 148].
    for ox in [-1.0, 0.0, 1.0] {
        let g = compute_framed_geometry(
            1200.0,
            600.0,
            148.0,
            210.0,
            PageArtworkFit::Cover,
            ImageRotation::Deg0,
            0.5, // Cover clamps zoom < 1.0 up to 1.0 so no gaps open.
            0.25,
            ox,
            0.0,
        );
        assert!((g.vis_h_mm - 210.0).abs() < 1e-6);
        assert!((g.vis_w_mm - 420.0).abs() < 1e-6);
        assert!(g.dx_mm <= 1e-6, "cover must never leave left gap: {g:?}");
        assert!(
            g.dx_mm + g.vis_w_mm >= 148.0 - 1e-6,
            "cover must never leave right gap: {g:?}"
        );
    }

    // Rotating 90° turns 1200x600 landscape into 600x1200 portrait (1:2).
    // In Cover on 148x210, width fills 148 mm and height becomes 296 mm; pre_rot swaps back.
    let g_rot = compute_framed_geometry(
        1200.0,
        600.0,
        148.0,
        210.0,
        PageArtworkFit::Cover,
        ImageRotation::Deg90,
        1.0,
        0.25,
        0.0,
        -1.0,
    );
    assert!((g_rot.vis_w_mm - 148.0).abs() < 1e-6);
    assert!((g_rot.vis_h_mm - 296.0).abs() < 1e-6);
    assert!((g_rot.pre_rot_w_mm - 296.0).abs() < 1e-6);
    assert!((g_rot.pre_rot_h_mm - 148.0).abs() < 1e-6);
    assert!((g_rot.dy_mm - 0.0).abs() < 1e-6);

    // Contain at zoom 0.5 centers a smaller emblem cleanly inside frame; offset -1..+1 stays inside.
    let g_small = compute_framed_geometry(
        1000.0,
        1000.0,
        148.0,
        210.0,
        PageArtworkFit::Contain,
        ImageRotation::Deg0,
        0.5,
        0.25,
        1.0,
        -1.0,
    );
    assert!((g_small.vis_w_mm - 74.0).abs() < 1e-6);
    assert!((g_small.vis_h_mm - 74.0).abs() < 1e-6);
    assert!((g_small.dx_mm - 74.0).abs() < 1e-6);
    assert!((g_small.dy_mm - 0.0).abs() < 1e-6);
}

#[test]
fn illustration_rotation_alignment_plate_fit_and_zoom_compile_and_update_dpi() {
    use quire_core::model::{ImageAlignment, ImageRotation, PageArtworkFit};

    let png_wide = common::make_png(1200, 600);
    let svg_art = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\" viewBox=\"0 0 200 100\"><rect width=\"200\" height=\"100\" fill=\"#444\"/></svg>".to_vec();

    let mut assets = AssetStore::default();
    assets.insert("wide", "image/png", png_wide);
    assets.insert("vec", "image/svg+xml", svg_art);

    let work = Work {
        metadata: WorkMetadata {
            title: "Framed Plates".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Opening text.".into())]),
                Block::Image {
                    asset_id: AssetId("wide".into()),
                    alt: "Wide map".into(),
                    caption: Some("A wide foldout map.".into()),
                },
                Block::Image {
                    asset_id: AssetId("vec".into()),
                    alt: "Vector crest".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };

    // Inline: rotate 90°, align left, zoom 1.5x, offset.
    let updated = session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                width_percent: Some(60.0),
                cap_to_natural_size: Some(false),
                rotation: Some(ImageRotation::Deg90),
                alignment: Some(ImageAlignment::Left),
                zoom: Some(1.5),
                offset_x: Some(-0.5),
                offset_y: Some(0.25),
                ..Default::default()
            },
        )
        .expect("configure inline framing");
    assert_eq!(updated.rotation, ImageRotation::Deg90);
    assert_eq!(updated.alignment, ImageAlignment::Left);
    assert!((updated.zoom - 1.5).abs() < 1e-6);

    let diag_inline = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap();
    let inline_dpi = diag_inline.effective_dpi.expect("raster dpi");

    // FullPagePlate Cover on wide 1200x600 (0°): stretches 600px across ~182mm -> ~84 DPI (critical).
    // Rotating 90° makes it 600x1200 portrait -> 600px across 148mm -> ~103 DPI (higher!).
    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                rotation: Some(ImageRotation::Deg0),
                zoom: Some(1.0),
                offset_x: Some(0.0),
                offset_y: Some(0.0),
                ..Default::default()
            },
        )
        .expect("plate cover deg0");
    let dpi_cover_0 = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap()
        .effective_dpi
        .unwrap();

    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                rotation: Some(ImageRotation::Deg90),
                ..Default::default()
            },
        )
        .expect("plate cover deg90");
    let dpi_cover_90 = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap()
        .effective_dpi
        .unwrap();
    assert!(
        dpi_cover_90 > dpi_cover_0 + 10.0,
        "rotating wide plate 90° into portrait cover should raise DPI ({dpi_cover_0} -> {dpi_cover_90}; inline was {inline_dpi})"
    );

    // SVG illustration with rotation + plate cover stays vector (effective_dpi None, Ok).
    session
        .configure_image(
            AssetId("vec".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                rotation: Some(ImageRotation::Deg270),
                zoom: Some(1.4),
                offset_x: Some(0.5),
                offset_y: Some(-0.5),
                ..Default::default()
            },
        )
        .expect("configure svg plate");
    let vec_diag = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "vec")
        .unwrap();
    assert_eq!(vec_diag.effective_dpi, None);
    assert_eq!(vec_diag.severity, DpiSeverity::Ok);
    assert_eq!(vec_diag.rotation, ImageRotation::Deg270);

    // Real Typst compilation succeeds with zero errors for both rotated raster & SVG plates.
    let compiled = session
        .compile_and_inspect(1)
        .expect("compile framed plates");
    assert!(compiled.total_pages >= 4);

    // Inline rotated + aligned compilation also succeeds.
    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::Inline),
                alignment: Some(ImageAlignment::Right),
                rotation: Some(ImageRotation::Deg180),
                zoom: Some(1.3),
                ..Default::default()
            },
        )
        .expect("switch back to inline");
    let compiled_inline = session
        .compile_and_inspect(1)
        .expect("compile framed inline");
    assert!(compiled_inline.total_pages >= 2);
}

#[test]
fn page_artwork_framing_compiles_updates_dpi_roundtrips_archive_and_cleans_on_clear() {
    use quire_core::model::{ImageRotation, PageArtworkFit, PageArtworkFramingPatch};
    use quire_core::typeset::PreviewFormat;

    let png_wide = common::make_png(1200, 600);
    let work = Work {
        metadata: WorkMetadata {
            title: "Custom Cover Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: Vec::new(),
            children: vec![LiteraryNode {
                id: NodeId(11),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body copy.".into())])],
                children: Vec::new(),
            }],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("cover-art", "image/png", png_wide));

    // Assign title, divider, and end artwork with Contain default first.
    let view_contain = session
        .set_typography(
            1,
            TypographyPatch {
                include_title_page: Some(true),
                title_page_asset: Some(Some(AssetId("cover-art".into()))),
                divider_page_assets: BTreeMap::from([(
                    NodeId(10),
                    Some(AssetId("cover-art".into())),
                )]),
                include_end_page: Some(true),
                end_page_asset: Some(Some(AssetId("cover-art".into()))),
                ..Default::default()
            },
        )
        .expect("assign artwork");
    let dpi_contain = view_contain
        .artwork_diagnostics
        .iter()
        .find(|d| d.role == quire_core::images::ImageRole::TitlePage)
        .unwrap()
        .effective_dpi
        .unwrap();
    // 1200px across 148mm -> ~205.9 DPI (Ok).
    assert!(
        dpi_contain >= 200.0,
        "expected >=200 DPI, got {dpi_contain}"
    );

    // Switch title to Cover + zoom 1.5, divider to Margins + Deg90, end to Contain + zoom 0.6.
    let view_framed = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_framing: Some(PageArtworkFramingPatch {
                    fit: Some(PageArtworkFit::Cover),
                    zoom: Some(1.5),
                    offset_x: Some(-0.4),
                    offset_y: Some(0.2),
                    ..Default::default()
                }),
                divider_page_framings: BTreeMap::from([(
                    NodeId(10),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Margins),
                        rotation: Some(ImageRotation::Deg90),
                        ..Default::default()
                    }),
                )]),
                end_page_framing: Some(PageArtworkFramingPatch {
                    fit: Some(PageArtworkFit::Contain),
                    zoom: Some(0.6),
                    offset_y: Some(-0.5),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .expect("apply page framing");

    let title_diag = view_framed
        .artwork_diagnostics
        .iter()
        .find(|d| d.role == quire_core::images::ImageRole::TitlePage)
        .unwrap();
    assert_eq!(title_diag.plate_fit, PageArtworkFit::Cover);
    assert!((title_diag.zoom - 1.5).abs() < 1e-6);
    assert!(
        title_diag.effective_dpi.unwrap() < 100.0,
        "zoomed Cover must drop DPI sharply (got {:?})",
        title_diag.effective_dpi
    );
    assert_eq!(title_diag.severity, DpiSeverity::Critical);

    // Compile full book + preview divider page cleanly.
    let compiled = session
        .compile_and_inspect(1)
        .expect("compile framed pages");
    assert_eq!(compiled.special_pages.len(), 3);
    let div_prev = session
        .preview_chapter(1, Some(NodeId(10)), 1, PreviewFormat::Svg)
        .expect("preview framed divider");
    assert_eq!(div_prev.svgs.len(), 1);

    // Archive round-trip preserves all three framings.
    let archive_bytes = session.export_project_archive().expect("export archive");
    let mut reloaded = quire_core::session::QuireSession::new();
    if let Some(fb) = common::load_test_font_bytes() {
        reloaded.add_font_bytes(fb);
    }
    reloaded
        .load_project_archive(&archive_bytes)
        .expect("import archive");
    let reloaded_view = reloaded.get_volume_settings(1).unwrap();
    assert_eq!(
        reloaded_view.layout.title_page_framing.fit,
        PageArtworkFit::Cover
    );
    assert!((reloaded_view.layout.title_page_framing.zoom - 1.5).abs() < 1e-6);
    assert_eq!(
        reloaded_view
            .layout
            .divider_page_framings
            .get(&NodeId(10))
            .unwrap()
            .rotation,
        ImageRotation::Deg90
    );
    assert!((reloaded_view.layout.end_page_framing.offset_y - (-0.5)).abs() < 1e-6);

    // Clearing title_page_asset resets title_page_framing back to default; ungrouping cleans divider_page_framings.
    let cleared = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_asset: Some(None),
                ..Default::default()
            },
        )
        .expect("clear title artwork");
    assert!(cleared.layout.title_page_framing.is_default());

    session
        .ungroup_literary(NodeId(10))
        .expect("ungroup container");
    let after_ungroup = session.get_volume_settings(1).unwrap();
    assert!(
        !after_ungroup
            .layout
            .divider_page_framings
            .contains_key(&NodeId(10))
    );

    // Orphan framings (without an asset, on leaf chapters, or unknown node ids) are rejected with field-named errors.
    let err_title = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_framing: Some(PageArtworkFramingPatch {
                    zoom: Some(1.5),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_title.to_string().contains("title_page_framing"),
        "expected title_page_framing error, got: {err_title}"
    );

    let err_end_clear = session
        .set_typography(
            1,
            TypographyPatch {
                end_page_asset: Some(None),
                end_page_framing: Some(PageArtworkFramingPatch {
                    zoom: Some(2.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_end_clear.to_string().contains("end_page_framing"),
        "expected end_page_framing error, got: {err_end_clear}"
    );

    let err_leaf = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_framings: BTreeMap::from([(
                    NodeId(11),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_leaf.to_string().contains("divider_page_framings"),
        "expected divider_page_framings leaf error, got: {err_leaf}"
    );

    let err_unknown = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_framings: BTreeMap::from([(
                    NodeId(9999),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_unknown.to_string().contains("divider_page_framings"),
        "expected divider_page_framings unknown-node error, got: {err_unknown}"
    );
}

#[test]
fn rotated_overflowing_artwork_covers_full_page_in_pdf_across_all_quarter_turns() {
    use quire_core::model::{ImageRotation, PageArtworkFit, PageArtworkFramingPatch};

    // Tall 400x800 PNG (1:2 portrait) rotated 90°/270° overflows A5 width in Cover;
    // wide 800x400 PNG overflows A5 width at 0°/180° and height at 90°/270°.
    let tall_png = common::make_png(400, 800);
    let wide_png = common::make_png(800, 400);

    let work = Work {
        metadata: WorkMetadata {
            title: "Rotated Cover Fidelity".into(),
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

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("tall", "image/png", tall_png));
    assert!(session.ensure_custom_asset("wide", "image/png", wide_png));

    let page_w_pt = 148.0 * 72.0 / 25.4;
    let page_h_pt = 210.0 * 72.0 / 25.4;

    let cases = [
        ("tall", ImageRotation::Deg90, 1.0, 0.0, 0.0),
        ("tall", ImageRotation::Deg90, 1.0, -1.0, 0.0),
        ("tall", ImageRotation::Deg90, 1.0, 1.0, 0.0),
        ("tall", ImageRotation::Deg90, 3.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg180, 1.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg180, 1.0, 1.0, 0.0),
        ("wide", ImageRotation::Deg270, 1.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg270, 1.0, 0.0, 1.0),
    ];

    for (asset, rot, zoom, ox, oy) in cases {
        session
            .set_typography(
                1,
                TypographyPatch {
                    include_title_page: Some(true),
                    title_page_asset: Some(Some(AssetId(asset.into()))),
                    title_page_framing: Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        rotation: Some(rot),
                        zoom: Some(zoom),
                        offset_x: Some(ox),
                        offset_y: Some(oy),
                    }),
                    ..Default::default()
                },
            )
            .expect("set rotated cover framing");

        session
            .compile_and_inspect(1)
            .expect("compile book for rotated cover");
        let pdf_bytes = session.compiled_pdf(1).expect("compiled pdf bytes");
        let doc = lopdf::Document::load_mem(pdf_bytes).expect("parse pdf");
        let page1_id = *doc.get_pages().get(&1).expect("page 1");
        let content = doc
            .get_and_decode_page_content(page1_id)
            .expect("decode page 1");

        // Walk PDF graphics state stack (`q`, `Q`, `cm`, `Do`) to find the image's device-space bbox.
        let mut stack: Vec<[f64; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mul = |a: [f64; 6], b: [f64; 6]| -> [f64; 6] {
            [
                b[0] * a[0] + b[1] * a[2],
                b[0] * a[1] + b[1] * a[3],
                b[2] * a[0] + b[3] * a[2],
                b[2] * a[1] + b[3] * a[3],
                b[4] * a[0] + b[5] * a[2] + a[4],
                b[4] * a[1] + b[5] * a[3] + a[5],
            ]
        };
        let mut found_bbox: Option<(f64, f64, f64, f64)> = None;
        for op in &content.operations {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap()),
                "Q" => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                "cm" if op.operands.len() == 6 => {
                    let nums: Vec<f64> = op
                        .operands
                        .iter()
                        .filter_map(|o| {
                            o.as_float()
                                .map(f64::from)
                                .or_else(|_| o.as_i64().map(|i| i as f64))
                                .ok()
                        })
                        .collect();
                    if nums.len() == 6 {
                        let m = [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]];
                        let top = stack.last_mut().unwrap();
                        *top = mul(*top, m);
                    }
                }
                "Do" => {
                    let m = *stack.last().unwrap();
                    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
                    let xs = corners.iter().map(|(x, y)| x * m[0] + y * m[2] + m[4]);
                    let ys = corners.iter().map(|(x, y)| x * m[1] + y * m[3] + m[5]);
                    let min_x = xs.clone().fold(f64::INFINITY, f64::min);
                    let max_x = xs.fold(f64::NEG_INFINITY, f64::max);
                    let min_y = ys.clone().fold(f64::INFINITY, f64::min);
                    let max_y = ys.fold(f64::NEG_INFINITY, f64::max);
                    found_bbox = Some((min_x, min_y, max_x, max_y));
                }
                _ => {}
            }
        }
        let (min_x, min_y, max_x, max_y) =
            found_bbox.expect("expected image Do operator on title page");
        assert!(
            min_x <= 0.5 && max_x >= page_w_pt - 0.5 && min_y <= 0.5 && max_y >= page_h_pt - 0.5,
            "case ({asset}, {rot:?}, zoom={zoom}, ox={ox}, oy={oy}) failed to cover A5 trim ({page_w_pt:.1}x{page_h_pt:.1}pt): got bbox ({min_x:.1}, {min_y:.1})..({max_x:.1}, {max_y:.1})"
        );
        // Verify exact edge alignment when pinned to left (-1), right (+1), or bottom (+1) in PDF coords (y=0 bottom).
        if (ox - (-1.0)).abs() < 1e-6 {
            assert!(
                min_x.abs() < 1.0,
                "ox=-1 must pin left edge to x=0, got min_x={min_x:.2} for ({asset}, {rot:?})"
            );
        }
        if (ox - 1.0).abs() < 1e-6 {
            assert!(
                (max_x - page_w_pt).abs() < 1.0,
                "ox=+1 must pin right edge to page_w, got max_x={max_x:.2} vs {page_w_pt:.2} for ({asset}, {rot:?})"
            );
        }
        if (oy - 1.0).abs() < 1e-6 {
            assert!(
                min_y.abs() < 1.0,
                "oy=+1 must pin bottom edge to y=0, got min_y={min_y:.2} for ({asset}, {rot:?})"
            );
        }
    }
}

#[test]
fn long_plate_caption_expands_band_on_small_trim_and_warns_past_cap() {
    use quire_core::model::PageArtworkFit;

    let img_bytes = common::make_png(600, 600);
    let mut assets = AssetStore::default();
    assets.insert("plate.png", "image/png", img_bytes.clone());
    let work = Work {
        metadata: WorkMetadata {
            title: "Plate Caption Test".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Opening text.".into())]),
                Block::Image {
                    asset_id: AssetId("plate.png".into()),
                    alt: "Plate".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("leaf-div", "image/png", img_bytes));

    // Leaf chapters have no divider page, so divider_page_assets rejects them consistently with divider_page_framings.
    let leaf_err = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_assets: BTreeMap::from([(
                    NodeId(1),
                    Some(AssetId("leaf-div".into())),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        leaf_err.to_string().contains("divider_page_assets[1]"),
        "expected field-named error, got {leaf_err}"
    );

    // Switch to A6 trim (105x148 mm) with 16/12/14/16 margins.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(105.0),
                trim_height_mm: Some(148.0),
                margin_inner_mm: Some(16.0),
                margin_outer_mm: Some(12.0),
                margin_top_mm: Some(14.0),
                margin_bottom_mm: Some(16.0),
                ..Default::default()
            },
        )
        .unwrap();

    let cap_500 =
        "Descriptive archival plate legend explaining provenance and woodblock craft. ".repeat(6);
    assert!(cap_500.chars().count() <= 500);
    session
        .configure_image(
            AssetId("plate.png".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                caption_override: Some(Some(cap_500.clone())),
                ..Default::default()
            },
        )
        .unwrap();
    let layout = session.get_volume_settings(1).unwrap().layout;
    let ((_, h_500), ov_500) = quire_core::images::plate_frame_mm_with_caption(
        &layout,
        PageArtworkFit::Cover,
        Some(&cap_500),
    );
    assert!(
        h_500 < 98.0 && !ov_500,
        "~460-char caption on A6 should shrink plate frame cleanly without overflow (h={h_500:.1}, ov={ov_500})"
    );
    let diag_500 = session.compile_and_inspect(1).unwrap();
    assert!(
        !diag_500
            .warnings
            .iter()
            .any(|w| w.contains("plate caption")),
        "caption fitting inside expanded band must not warn: {:?}",
        diag_500.warnings
    );

    // On a miniature trim (85x115 mm), a max-length 500-char caption hits the 55% reserve cap
    // and emits a clear compile warning instead of silently clipping.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(85.0),
                trim_height_mm: Some(115.0),
                margin_inner_mm: Some(12.0),
                margin_outer_mm: Some(10.0),
                margin_top_mm: Some(10.0),
                margin_bottom_mm: Some(14.0),
                ..Default::default()
            },
        )
        .unwrap();
    let mini_layout = session.get_volume_settings(1).unwrap().layout;
    let (_, ov_mini) = quire_core::images::plate_frame_mm_with_caption(
        &mini_layout,
        PageArtworkFit::Cover,
        Some(&cap_500),
    );
    assert!(ov_mini);
    let diag_mini = session.compile_and_inspect(1).unwrap();
    assert!(
        diag_mini
            .warnings
            .iter()
            .any(|w| w.contains("plate caption") && w.contains("plate.png")),
        "overflowing miniature-trim caption must emit plate caption warning: {:?}",
        diag_mini.warnings
    );
}
fn compile_trace_count(session: &quire_core::session::QuireSession) -> usize {
    session
        .export_trace_report()
        .traces
        .iter()
        .filter(|e| e.op == "compile_book")
        .count()
}

/// Builds a deterministic book whose single chapter ends with 1-3 trailing lines on its final
/// page so `nudge_trailing_pages` can pull it back cleanly.
fn build_short_trailing_work() -> Option<(Work, quire_core::session::QuireSession)> {
    let sentence =
        "The binder folded linen sheets into signatures and pressed every spine under oak boards. ";
    let mut blocks: Vec<Block> = (0..18)
        .map(|i| {
            Block::paragraph(vec![Inline::Text(format!(
                "Paragraph {i}: {}",
                sentence.repeat(3)
            ))])
        })
        .collect();
    for extra in 0..25 {
        blocks.push(Block::paragraph(vec![Inline::Text(format!(
            "Tail {extra}: {sentence}"
        ))]));
        let work = Work {
            metadata: WorkMetadata {
                title: "Nudge Cache Test".into(),
                authors: vec!["Binder".into()],
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: blocks.clone(),
                children: Vec::new(),
            }],
            assets: AssetStore::default(),
            ..Default::default()
        };
        let mut s = common::make_session(work.clone(), true)?;
        let diag = s.compile_and_inspect(1).unwrap();
        if diag.short_trailing_pages.len() == 1 && diag.short_trailing_pages[0].trailing_lines <= 3
        {
            return Some((work, s));
        }
    }
    panic!("failed to construct a chapter with 1-3 trailing lines");
}

#[test]
fn nudge_trailing_pages_dry_run_cache_reuses_compile_supports_undo_and_invalidates_on_edits() {
    let Some((work, mut session)) = build_short_trailing_work() else {
        return;
    };
    let mut uncached_session = common::make_session(work.clone(), true).unwrap();

    // 1. Dry-run miss compiles and populates cache without mutating chapter_overrides.
    session.clear_traces();
    let dry1 = session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .expect("first dry-run");
    assert!(dry1.dry_run);
    assert_eq!(dry1.actions.len(), 1);
    assert!(
        dry1.actions[0].resolved,
        "expected trailing page to resolve under nudge: {dry1:?}"
    );
    assert_eq!(dry1.after_short_trailing, 0);
    assert!(dry1.after_pages < dry1.before_pages);
    assert_eq!(compile_trace_count(&session), 1);
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );

    // 2. Repeated dry-run with same key hits cache with 0 compiles.
    session.clear_traces();
    let dry2 = session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .expect("second dry-run cache hit");
    assert_eq!(compile_trace_count(&session), 0);
    assert!(dry2.dry_run);
    assert_eq!(dry2.before_pages, dry1.before_pages);
    assert_eq!(dry2.after_pages, dry1.after_pages);
    assert_eq!(dry2.actions.len(), dry1.actions.len());

    // 3. Immediate apply hits cache with 0 compiles and matches direct uncached apply identically.
    session.clear_traces();
    let applied = session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .expect("cached apply");
    assert_eq!(
        compile_trace_count(&session),
        0,
        "full-resolution cached apply must not recompile"
    );
    assert!(!applied.dry_run);
    assert_eq!(applied.before_pages, dry1.before_pages);
    assert_eq!(applied.after_pages, dry1.after_pages);
    assert_eq!(applied.after_short_trailing, 0);
    assert_eq!(applied.after_sheets, dry1.after_sheets);
    assert!(session.compiled_pdf(1).is_some());

    let direct = uncached_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .expect("uncached apply");
    assert_eq!(applied.before_pages, direct.before_pages);
    assert_eq!(applied.after_pages, direct.after_pages);
    assert_eq!(applied.after_short_trailing, direct.after_short_trailing);
    assert_eq!(applied.after_sheets, direct.after_sheets);
    assert_eq!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides,
        uncached_session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
    );

    // Follow-up compile_and_inspect after cached apply hits the warm compiled_cache directly.
    session.clear_traces();
    let fresh = session.compile_and_inspect(1).unwrap();
    assert_eq!(fresh.total_pages, applied.after_pages);
    assert_eq!(
        fresh.short_trailing_pages.len(),
        applied.after_short_trailing
    );
    assert_eq!(fresh.signature_plan.total_sheets, applied.after_sheets);
    assert!(
        session
            .export_trace_report()
            .traces
            .iter()
            .any(|e| e.op == "compile_book" && e.summary.contains("cached=true")),
        "compile_and_inspect right after cached nudge apply should reuse compiled_cache"
    );

    // 4. Undo removes overrides cleanly and invalidates cache; redo restores overrides.
    let undone = session.undo().expect("undo cached nudge");
    assert_eq!(undone.reverted_action, "nudge_trailing_pages");
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
    let redone = session.redo().expect("redo cached nudge");
    assert_eq!(redone.reapplied_action, "nudge_trailing_pages");
    assert!(
        !session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
    session.undo().unwrap();

    // 5. Negative-zero vs positive-zero cache key normalization (no-op apply pushes no undo).
    let undo_before_noop = session.undo_depth();
    let zero_dry = session.nudge_trailing_pages(1, 0.0, 0.0, true).unwrap();
    assert!(zero_dry.actions.is_empty());
    session.clear_traces();
    let neg_zero_dry = session.nudge_trailing_pages(1, -0.0, -0.0, true).unwrap();
    assert_eq!(compile_trace_count(&session), 0);
    assert!(neg_zero_dry.dry_run);
    session.clear_traces();
    let neg_zero_apply = session.nudge_trailing_pages(1, -0.0, -0.0, false).unwrap();
    assert_eq!(compile_trace_count(&session), 0);
    assert!(!neg_zero_apply.dry_run);
    assert_eq!(session.undo_depth(), undo_before_noop);

    // 6. Typography change between dry-run and apply invalidates the cache.
    session.nudge_trailing_pages(1, 1.0, 0.02, true).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                font_size_pt: Some(11.5),
                ..Default::default()
            },
        )
        .unwrap();
    session.clear_traces();
    let _ = session.nudge_trailing_pages(1, 1.0, 0.02, false).unwrap();
    assert!(
        compile_trace_count(&session) >= 1,
        "typography edit must invalidate nudge cache"
    );

    // 7. Text change between dry-run and apply invalidates the cache.
    let mut text_session = common::make_session(work.clone(), true).unwrap();
    text_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    text_session
        .edit_block(NodeId(1), 0, "Edited opening paragraph text.".into())
        .unwrap();
    text_session.clear_traces();
    let _ = text_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert!(
        compile_trace_count(&text_session) >= 1,
        "text edit must invalidate nudge cache"
    );

    // 8. Non-PDF-invalidating imposition change between dry-run and apply invalidates the cache.
    let mut imp_session = common::make_session(work.clone(), true).unwrap();
    let imp_dry = imp_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    imp_session
        .set_imposition(
            1,
            ImpositionPatch {
                format: Some(quire_core::model::ImpositionFormat::Octavo),
                ..Default::default()
            },
        )
        .unwrap();
    imp_session.clear_traces();
    let imp_apply = imp_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert!(
        compile_trace_count(&imp_session) >= 1,
        "imposition edit must invalidate nudge cache"
    );
    assert_ne!(
        imp_apply.after_sheets, imp_dry.after_sheets,
        "sheet count must reflect updated Octavo imposition rather than stale Folio cache"
    );

    // 9. LowMemory profile omits cached CompiledBook so apply runs a single compile (not 2).
    let mut low_session = common::make_session(work, true).unwrap();
    low_session.set_memory_profile(quire_core::typeset::MemoryProfile::LowMemory);
    let low_dry = low_session
        .nudge_trailing_pages(1, 1.0, 0.02, true)
        .unwrap();
    assert_eq!(low_dry.after_short_trailing, 0);
    low_session.clear_traces();
    let low_apply = low_session
        .nudge_trailing_pages(1, 1.0, 0.02, false)
        .unwrap();
    assert_eq!(
        compile_trace_count(&low_session),
        1,
        "LowMemory cache hit must run exactly one compile"
    );
    assert_eq!(low_apply.after_pages, low_dry.after_pages);
    assert_eq!(low_apply.after_short_trailing, 0);
    assert!(
        !low_session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides
            .is_empty()
    );
}

#[test]
fn block_alignment_typst_rendering_drop_cap_skip_and_archive_roundtrip() {
    use quire_core::edit::{ReadChapterOptions, TextFormat};

    let Some(_fonts) = common::load_test_font() else {
        return;
    };

    let work = Work {
        metadata: WorkMetadata {
            title: "Aligned Proof".into(),
            authors: vec!["Quire".into()],
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter One".into(),
            blocks: vec![
                Block::aligned_paragraph(
                    vec![Inline::Emphasis(vec![Inline::Text(
                        "For every careful reader".into(),
                    )])],
                    Some(TextAlign::Center),
                ),
                Block::paragraph(vec![
                    Inline::Text("Long opening body paragraph that should receive the classic drop cap without crashing or losing ".into()),
                    Inline::Strong(vec![Inline::Text("bold emphasis".into())]),
                    Inline::Text(" across wrapped lines on the print page. ".repeat(4)),
                ]),
                Block::Heading {
                    level: 2,
                    content: vec![Inline::Text("Section Right".into())],
                    align: Some(TextAlign::Right),
                },
                Block::aligned_paragraph(
                    vec![Inline::Text("Left aligned verse line".into())],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text("Center aligned line".into())],
                    Some(TextAlign::Center),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text("Right aligned dateline".into())],
                    Some(TextAlign::Right),
                ),
                Block::BlockQuote(vec![
                    Block::paragraph(vec![Inline::Emphasis(vec![Inline::Text(
                        "A quoted epigraph line.".into(),
                    )])]),
                    Block::aligned_paragraph(
                        vec![Inline::Text("-- Author Name".into())],
                        Some(TextAlign::Right),
                    ),
                ]),
            ],
            children: Vec::new(),
        }],
        ..Default::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![3usize]));
    session
        .set_typography(
            1,
            TypographyPatch {
                drop_cap: Some(DropCapStyle::Typographic {
                    font_family: None,
                    lines: 3,
                    gap_mm: 2.0,
                }),
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .unwrap();

    // 1. Typst compiles cleanly with aligned paragraphs, aligned heading, aligned blockquote
    //    child, keep_with_next on aligned paragraph, and drop cap falling through to block 1.
    let diag = session.compile_and_inspect(1).unwrap();
    assert!(diag.total_pages >= 1);
    assert!(session.compiled_pdf(1).is_some_and(|b| !b.is_empty()));

    let preview = session
        .preview_chapter(1, Some(NodeId(1)), 4, PreviewFormat::Svg)
        .unwrap();
    assert!(
        !preview.svgs.is_empty(),
        "expected SVG preview for aligned chapter"
    );

    // Inspect compiled Typst frames directly to assert geometric ordering: left_x < center_x < right_x
    // and that the drop cap sits on block 1 ("Long opening...") rather than block 0 ("For every...").
    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &fonts,
        &lib,
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("direct Typst compile");

    let mut lines: Vec<(f64, String)> = Vec::new();
    fn collect_lines(frame: &typst::layout::Frame, ox: f64, out: &mut Vec<(f64, String)>) {
        use typst::layout::FrameItem;
        for (pos, item) in frame.items() {
            let x = ox + pos.x.to_pt();
            match item {
                FrameItem::Group(g) => collect_lines(&g.frame, x, out),
                FrameItem::Text(t) => {
                    let s: String = t.text.to_string();
                    if !s.trim().is_empty() {
                        out.push((x, s));
                    }
                }
                _ => {}
            }
        }
    }
    for page in doc.pages() {
        collect_lines(&page.frame, 0.0, &mut lines);
    }

    assert!(
        !lines.iter().any(|(_, t)| t.trim() == ";"),
        "aligned Typst blocks must never emit stray semicolons: {lines:?}"
    );
    let find_x = |needle: &str| -> f64 {
        lines
            .iter()
            .find(|(_, t)| t.contains(needle))
            .map(|(x, _)| *x)
            .unwrap_or_else(|| panic!("expected line containing {needle:?} in {lines:?}"))
    };
    let left_x = find_x("Left aligned verse");
    let center_x = find_x("Center aligned line");
    let right_x = find_x("Right aligned dateline");
    assert!(
        left_x + 5.0 < center_x && center_x + 5.0 < right_x,
        "expected left_x ({left_x}) < center_x ({center_x}) < right_x ({right_x})"
    );
    // Drop cap skipped the centered dedication and split 'L' from "Long opening...".
    assert!(
        lines
            .iter()
            .any(|(_, t)| t.contains("For every careful reader")),
        "centered dedication must stay intact without drop-cap split"
    );

    // 2. .quire archive save/load round-trips every block alignment and inline span losslessly.
    let archive_bytes = session.export_project_archive().unwrap();
    let mut restored = quire_core::session::QuireSession::new();
    restored.load_project_archive(&archive_bytes).unwrap();
    let ch = restored
        .read_chapter_with(
            NodeId(1),
            0,
            20,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_inlines: true,
            },
        )
        .unwrap();
    assert_eq!(ch.blocks[0].align, Some(TextAlign::Center));
    assert_eq!(
        ch.blocks[0].markup.as_deref(),
        Some("<i>For every careful reader</i>")
    );
    assert_eq!(ch.blocks[1].align, None);
    assert_eq!(ch.blocks[2].align, Some(TextAlign::Right));
    assert_eq!(ch.blocks[2].heading_level, Some(2));
    assert_eq!(ch.blocks[3].align, Some(TextAlign::Left));
    assert_eq!(ch.blocks[4].align, Some(TextAlign::Center));
    assert_eq!(ch.blocks[5].align, Some(TextAlign::Right));
    let quote_children = ch.blocks[6].children.as_ref().expect("blockquote children");
    assert_eq!(quote_children.len(), 2);
    assert_eq!(quote_children[0].align, None);
    assert_eq!(quote_children[1].align, Some(TextAlign::Right));
}

#[test]
fn typst_preserves_numbered_line_after_br_dropcap_trailing_footnote_and_double_newlines() {
    use quire_core::edit::parse_inlines_markup;
    use quire_core::model::{DropCapStyle, TextAlign};
    use typst::layout::{Frame, FrameItem};

    fn collect_text(frame: &Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => collect_text(&g.frame, out),
                FrameItem::Text(t) => {
                    out.push_str(&t.text);
                    out.push(' ');
                }
                _ => {}
            }
        }
    }

    let work = Work {
        metadata: WorkMetadata {
            title: "Print Fidelity Proof".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Drop-cap opening paragraph with a trailing footnote preceded by whitespace.
                Block::paragraph(
                    parse_inlines_markup(
                        "Once upon a quiet evening the binder sewed linen cords carefully <fn>DROPCAP_FN_KEEP</fn>",
                    )
                    .unwrap(),
                ),
                // Centered paragraph with <br/> followed by a numbered line (must NEVER be dropped as #enum).
                Block::aligned_paragraph(
                    parse_inlines_markup("First<br/>1984. KEPT_AFTER_BR").unwrap(),
                    Some(TextAlign::Center),
                ),
                // Bold span containing <br/> followed by a numbered line.
                Block::paragraph(
                    parse_inlines_markup("<b>Bold1<br/>2. KEPT_IN_BOLD</b>").unwrap(),
                ),
                // Raw double newline in text leaf (must stay spaced, never glue WORD_AWORD_B or warn).
                Block::aligned_paragraph(
                    vec![Inline::Text("WORD_A\n\nWORD_B\n5. KEPT_NL".into())],
                    Some(TextAlign::Center),
                ),
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                drop_cap: Some(DropCapStyle::Typographic {
                    font_family: None,
                    lines: 3,
                    gap_mm: 2.0,
                }),
                ..Default::default()
            },
        )
        .unwrap();

    let diag = session.compile_and_inspect(1).unwrap();
    let unexpected_warnings: Vec<&String> = diag
        .warnings
        .iter()
        .filter(|w| !w.contains("no bold face loaded"))
        .collect();
    assert!(
        unexpected_warnings.is_empty(),
        "expected zero Typst layout warnings, got: {unexpected_warnings:?}"
    );

    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &fonts,
        &lib,
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("direct Typst compile");

    let mut all_text = String::new();
    for page in doc.pages() {
        collect_text(&page.frame, &mut all_text);
    }

    assert!(
        all_text.contains("DROPCAP_FN_KEEP"),
        "drop-cap trailing footnote must print: {all_text}"
    );
    assert!(
        all_text.contains("1984.") && all_text.contains("KEPT_AFTER_BR"),
        "numbered line after <br/> must print: {all_text}"
    );
    assert!(
        all_text.contains("2.") && all_text.contains("KEPT_IN_BOLD"),
        "numbered line after <br/> inside <b> must print: {all_text}"
    );
    assert!(
        all_text.contains("WORD_A WORD_B") && all_text.contains("KEPT_NL"),
        "raw double newline must stay spaced without gluing words: {all_text}"
    );
}

#[test]
fn typst_string_literals_preserve_numbered_inline_wrappers_nbsp_nested_emph_and_align_undo() {
    use quire_core::diagnostics::{WarningCode, classify_warning};
    use quire_core::edit::{BlockAlignPatch, ReadChapterOptions, TextFormat, parse_inlines_markup};
    use quire_core::model::TextAlign;
    use typst::layout::{Frame, FrameItem};

    fn collect_text(frame: &Frame, out: &mut String) {
        for (_, item) in frame.items() {
            match item {
                FrameItem::Group(g) => collect_text(&g.frame, out),
                FrameItem::Text(t) => {
                    out.push_str(&t.text);
                    out.push(' ');
                }
                _ => {}
            }
        }
    }

    // Verify DroppedContent diagnostic classification covers Typst ignored-content warnings.
    assert_eq!(
        classify_warning("block may not occur inside of a paragraph and was ignored").code,
        WarningCode::DroppedContent
    );

    let work = Work {
        metadata: WorkMetadata {
            title: "String Literal Print Fidelity".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Leading numbered inline wrapper on chapter's first paragraph (was dropped by Typst #enum).
                Block::paragraph(
                    parse_inlines_markup("<i>1984. Was a year</i> first-para-A.").unwrap(),
                ),
                // Centered bold numbered lead.
                Block::aligned_paragraph(
                    parse_inlines_markup("<b>3. Centered lead</b> tail-B.").unwrap(),
                    Some(TextAlign::Center),
                ),
                // Right-aligned NBSP numbered marker.
                Block::aligned_paragraph(
                    vec![Inline::Text("7.\u{00a0}NBSP marker tail-C".into())],
                    Some(TextAlign::Right),
                ),
                // Superscript and footnote with numbered italic starts + nested italic collapsing.
                Block::paragraph(
                    parse_inlines_markup(
                        "x<sup>2. sup</sup> note<fn><i>3. it</i></fn> and <i><i>nested italic</i></i>.",
                    )
                    .unwrap(),
                ),
                // Heading, blockquote, list item, and table cell starting with numbered inline wrappers.
                Block::heading(
                    2,
                    parse_inlines_markup("<i>7. Emph heading</i> tail-D").unwrap(),
                ),
                Block::BlockQuote(vec![Block::paragraph(
                    parse_inlines_markup("<i>5. Quote item</i> tail-E").unwrap(),
                )]),
                Block::List {
                    ordered: false,
                    items: vec![parse_inlines_markup("<i>9. List item</i> tail-F").unwrap()],
                },
                Block::Table {
                    headers: vec![vec![Inline::Text("Col".into())]],
                    rows: vec![vec![
                        parse_inlines_markup("<i>11. Cell item</i> tail-G").unwrap(),
                    ]],
                },
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let mut session = common::make_session(work, true).unwrap();
    let diag = session.compile_and_inspect(1).unwrap();
    let unexpected: Vec<&String> = diag
        .warnings
        .iter()
        .filter(|w| !w.contains("no bold face loaded") && !w.contains("no italic face loaded"))
        .collect();
    assert!(
        unexpected.is_empty(),
        "expected zero Typst layout/dropped-content warnings, got: {unexpected:?}"
    );

    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let (doc, _, _) = compile_document_with_library(
        project.work().unwrap(),
        book,
        &fonts,
        &lib,
        &project.custom_assets,
        &project.image_overrides,
        &book.imposition,
    )
    .expect("direct Typst compile");

    let mut all_text = String::new();
    for page in doc.pages() {
        collect_text(&page.frame, &mut all_text);
    }

    for needle in [
        "1984. Was a year",
        "first-para-A.",
        "3. Centered lead",
        "tail-B.",
        "NBSP marker tail-C",
        "2. sup",
        "3. it",
        "nested italic",
        "7. Emph heading",
        "tail-D",
        "5. Quote item",
        "9. List item",
        "11. Cell item",
    ] {
        assert!(
            all_text.contains(needle),
            "expected {needle:?} to survive Typst compile intact; got: {all_text}"
        );
    }

    // Alignment-only edit records a distinct "edit_block_align" undo action,
    // both when `new_text` is omitted and when `new_text` equals the existing text.
    session
        .edit_block_with(
            NodeId(1),
            0,
            None,
            TextFormat::Plain,
            Some(BlockAlignPatch::Right),
        )
        .unwrap();
    let undo_rep = session.undo().unwrap();
    assert_eq!(undo_rep.reverted_action, "edit_block_align");

    let current_markup = session
        .read_chapter_with(
            NodeId(1),
            0,
            1,
            ReadChapterOptions {
                format: TextFormat::Markup,
                include_inlines: false,
            },
        )
        .unwrap()
        .blocks[0]
        .markup
        .clone()
        .unwrap();
    session
        .edit_block_with(
            NodeId(1),
            0,
            Some(current_markup),
            TextFormat::Markup,
            Some(BlockAlignPatch::Center),
        )
        .unwrap();
    let undo_same_text = session.undo().unwrap();
    assert_eq!(undo_same_text.reverted_action, "edit_block_align");
}

#[test]
fn typst_normalizes_whitespace_inside_string_literals_and_drop_cap_preserves_non_alpha_styled_leads()
 {
    use quire_core::edit::parse_inlines_markup;
    use quire_core::model::{DropCapStyle, TextAlign};

    // 1. Whitespace normalization across <br/>, inline boundaries, trailing spaces on right-aligned
    //    blocks, tabs, and Unicode line/paragraph separators.
    let ws_work = Work {
        metadata: WorkMetadata {
            title: "Whitespace Proof".into(),
            authors: vec!["Quire".into()],
            ..WorkMetadata::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                // Verse lines after <br/> with leading pretty-print indentation must stay flush left.
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Verse line one,".into()),
                        Inline::LineBreak,
                        Inline::Text("\n   verse line two,".into()),
                        Inline::LineBreak,
                        Inline::Text("\n   verse line three.".into()),
                    ],
                    Some(TextAlign::Left),
                ),
                // Double spaces across inline edges and whitespace-only styled spans collapse to one space.
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("aa ".into()),
                        Inline::Emphasis(vec![Inline::Text(" bb".into())]),
                        Inline::Text(" ".into()),
                        Inline::Strong(vec![Inline::Text(" ".into())]),
                        Inline::Text(" cc".into()),
                    ],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text("aa bb cc".into())],
                    Some(TextAlign::Left),
                ),
                // Leading space inside italic does not indent; trailing space inside italic does not
                // shift right-aligned text off the right margin.
                Block::aligned_paragraph(
                    vec![Inline::Emphasis(vec![Inline::Text(" lead-flush".into())])],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Signed, ".into()),
                        Inline::Emphasis(vec![Inline::Text("Name ".into())]),
                    ],
                    Some(TextAlign::Right),
                ),
                Block::aligned_paragraph(
                    vec![
                        Inline::Text("Signed, ".into()),
                        Inline::Emphasis(vec![Inline::Text("Name".into())]),
                    ],
                    Some(TextAlign::Right),
                ),
                // Tabs and Unicode line/paragraph separators fold to single spaces (never glued or broken).
                Block::aligned_paragraph(
                    vec![Inline::Text("Three.\tTabbed\t\tword.".into())],
                    Some(TextAlign::Left),
                ),
                Block::aligned_paragraph(
                    vec![Inline::Text(
                        "SepA\u{2028}SepB\u{2029}SepC\u{0085}SepD\x0BSepE\x0CSepF".into(),
                    )],
                    Some(TextAlign::Left),
                ),
            ],
            children: vec![],
        }],
        ..Work::default()
    };

    let fonts = common::load_test_font().unwrap();
    let lib = new_library();
    let mut ws_book = Project::from_work(ws_work.clone()).volumes[0].clone();
    ws_book.layout.include_title_page = false;
    let (ws_doc, _, _) = compile_document_with_library(
        &ws_work,
        &ws_book,
        &fonts,
        &lib,
        &AssetStore::default(),
        &BTreeMap::new(),
        &ws_book.imposition,
    )
    .expect("compile whitespace work");
    let lines = common::extract_frame_lines(&ws_doc.pages()[0].frame, 0.0, 900.0);
    let find_line = |needle: &str| {
        lines
            .iter()
            .find(|l| l.text.contains(needle))
            .unwrap_or_else(|| panic!("missing line containing {needle:?} in {lines:?}"))
    };

    let v1 = find_line("Verse line one,");
    let v2 = find_line("verse line two,");
    let v3 = find_line("verse line three.");
    assert!(
        (v1.min_x_pt - v2.min_x_pt).abs() <= 0.25 && (v1.min_x_pt - v3.min_x_pt).abs() <= 0.25,
        "lines after <br/> must not be indented: v1={v1:?}, v2={v2:?}, v3={v3:?}"
    );

    let lead_line = find_line("lead-flush");
    assert!(
        (lead_line.min_x_pt - v1.min_x_pt).abs() <= 0.25,
        "leading space inside <i> must be trimmed: lead={lead_line:?}, ref={v1:?}"
    );

    let aa_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.text.contains("aa") && l.text.contains("cc"))
        .collect();
    assert_eq!(
        aa_lines.len(),
        2,
        "expected two 'aa bb cc' lines: {lines:?}"
    );
    let w_styled = aa_lines[0].max_x_pt - aa_lines[0].min_x_pt;
    let w_plain = aa_lines[1].max_x_pt - aa_lines[1].min_x_pt;
    assert!(
        (w_styled - w_plain).abs() <= 1.0,
        "collapsed inter-inline spaces must not double-width: styled={w_styled:.2}pt vs plain={w_plain:.2}pt"
    );

    let signed_lines: Vec<_> = lines
        .iter()
        .filter(|l| l.text.contains("Signed,"))
        .collect();
    assert_eq!(
        signed_lines.len(),
        2,
        "expected two Signed lines: {lines:?}"
    );
    assert!(
        (signed_lines[0].max_x_pt - signed_lines[1].max_x_pt).abs() <= 0.25,
        "trailing space inside <i> must not pull right-aligned text off margin: {signed_lines:?}"
    );

    let tab_line = find_line("Three.");
    assert!(
        tab_line.text.contains("Three. Tabbed word."),
        "tabs must fold to single spaces, never glue words: {tab_line:?}"
    );

    let sep_line = find_line("SepA");
    assert!(
        sep_line.text.contains("SepA SepB SepC SepD SepE SepF"),
        "Unicode separators/VT/FF must fold to single spaces on one line: {sep_line:?}"
    );

    // 2. Drop caps must NEVER silently delete an opening styled run whose first char is non-alphabetic.
    for (label, markup, must_keep) in [
        (
            "italic quoted lead",
            "<i>\"Quoted italic\"</i> and the story goes on cleanly.",
            "Quoted italic",
        ),
        (
            "bold digit lead",
            "<b>1984</b> was a bright cold day in April.",
            "1984",
        ),
        (
            "superscript lead",
            "<sup>1</sup>Opening numbered note goes here.",
            "Opening numbered note",
        ),
    ] {
        let dc_work = Work {
            metadata: WorkMetadata {
                title: "Drop Cap Guard".into(),
                authors: vec!["Quire".into()],
                ..WorkMetadata::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(parse_inlines_markup(markup).unwrap())],
                children: vec![],
            }],
            ..Work::default()
        };
        let mut dc_book = Project::from_work(dc_work.clone()).volumes[0].clone();
        dc_book.layout.include_title_page = false;
        dc_book.layout.drop_cap = DropCapStyle::Typographic {
            font_family: None,
            lines: 3,
            gap_mm: 2.0,
        };
        let (dc_doc, _, _) = compile_document_with_library(
            &dc_work,
            &dc_book,
            &fonts,
            &lib,
            &AssetStore::default(),
            &BTreeMap::new(),
            &dc_book.imposition,
        )
        .expect("compile drop-cap guard work");
        let dc_text: String = common::extract_frame_lines(&dc_doc.pages()[0].frame, 0.0, 900.0)
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            dc_text.contains(must_keep),
            "drop cap ({label}) dropped opening text; expected {must_keep:?} in {dc_text:?}"
        );
    }
}
