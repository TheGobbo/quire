use std::collections::BTreeMap;

use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    AssetStore, Block, DEFAULT_PAPER_CALIPER_MM, DropCapStyle, Inline, LayoutSpec, LiteraryNode,
    MM_TO_PT, NodeId, NodeKind, PhysicalBook, TextAlign, TocConfig, Work, WorkMetadata,
};
use quire_core::session::TypographyPatch;
use quire_core::typeset::{
    PreviewFormat, compile_book, compile_document_with_library, new_library,
};

use crate::common;

#[test]
fn chapter_artwork_only_replaces_the_same_initial_in_structure_preview_and_print() {
    use quire_core::diagnostics::{StructuredWarning, WarningDetail};
    use quire_core::model::{ImagePlacement, ImageSpecPatch};
    use quire_core::session::{ChapterOverridePatch, QuireSession};

    let body = "Before the sun rose the family walked back to the river.";
    let replacement = "During the night the boats came back to the village.";
    let id = NodeId(1);
    for (name, align) in [
        ("init-b", TextAlign::Center),
        ("B_ornate", TextAlign::Left),
        ("Antique", TextAlign::Right),
    ] {
        let mut work = Work::default();
        let figure = work
            .assets
            .insert("river", "image/png", common::make_png(64, 32));
        let art = work
            .assets
            .insert(name, "image/png", common::make_png(64, 64));
        let text = |s: &str| vec![Inline::Text(s.to_string())];
        work.tree.push(LiteraryNode {
            id,
            kind: NodeKind::Chapter,
            title: "Dawn".into(),
            blocks: vec![
                Block::aligned_paragraph(text("All is well."), Some(align)),
                Block::Image {
                    asset_id: figure.clone(),
                    alt: "River".into(),
                    caption: None,
                },
                Block::paragraph(text("Figure 1. The river at sunrise.")),
                Block::paragraph(text(body)),
            ],
            children: vec![],
        });
        let Some(mut session) = common::make_session(work, true) else {
            return;
        };
        let patch = TypographyPatch {
            include_title_page: Some(false),
            chapter_overrides: BTreeMap::from([(
                id,
                Some(ChapterOverridePatch {
                    drop_cap_asset: Some(Some(art)),
                    ..Default::default()
                }),
            )]),
            ..Default::default()
        };
        let settings = session.set_typography(1, patch.clone()).unwrap();
        assert_eq!(
            settings.layout.chapter_overrides[&id].drop_cap_letter,
            Some('B')
        );

        let check = |session: &mut QuireSession, letter: &str, printed: &str| {
            let skipped = |warnings: &[StructuredWarning]| {
                warnings.iter().any(|warning| {
                    matches!(&warning.detail, Some(WarningDetail::DropCapSkipped { node_id, asset_id })
                        if *node_id == id.0 && asset_id == name)
                })
            };
            let tree = session.inspect_structure(0, 1).unwrap().tree;
            assert_eq!(tree[0].opening_letter.as_deref(), Some(letter), "{name}");
            let preview = session
                .preview_chapter(1, Some(id), 2, PreviewFormat::Pdf)
                .unwrap();
            let book = session.compile_and_inspect(1).unwrap();
            assert_eq!(
                book.chapters[0].opening_letter.as_deref(),
                Some(letter),
                "{name}"
            );
            assert_eq!(skipped(&book.structured_warnings), letter != "B", "{name}");
            assert_eq!(
                skipped(&preview.structured_warnings),
                letter != "B",
                "{name}"
            );
            for pdf in [
                preview.pdf_bytes.as_deref().unwrap(),
                session.compiled_pdf(1).unwrap(),
            ] {
                if let Some(text) = common::pdftotext(pdf, &["-layout"]) {
                    assert!(
                        text.split_whitespace().any(|word| word == printed),
                        "{name}: {text}"
                    );
                }
            }
        };
        check(&mut session, "B", "efore");
        session
            .configure_image(
                figure,
                ImageSpecPatch {
                    placement: Some(ImagePlacement::Hidden),
                    ..Default::default()
                },
            )
            .unwrap();
        check(&mut session, "F", "Figure");
        session.undo().unwrap();
        session.edit_block(id, 3, replacement.into()).unwrap();
        // Re-applying the existing asset with other typography edits must not rebind it.
        session.set_typography(1, patch).unwrap();
        let archive = session.export_project_archive().unwrap();
        session.load_project_archive(&archive).unwrap();
        check(&mut session, "D", "During");
        session.edit_block(id, 3, body.into()).unwrap();
        check(&mut session, "B", "efore");
    }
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
                include_neighbors: false,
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
fn drop_cap_preserves_line_breaks_and_nbsp_in_opening_paragraph() {
    use std::collections::HashMap;

    use quire_core::typeset::generate_typst_source;

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let work = Work {
        metadata: WorkMetadata {
            title: "Drop Cap Breaks".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![
                Inline::Text("First line beside cap,".into()),
                Inline::LineBreak,
                Inline::Text("Second line with Mr.\u{00A0}Darcy,".into()),
                Inline::LineBreak,
                Inline::Text(
                    "Third line beside the drop cap continues with enough prose words to flow below into the full width body.".into(),
                ),
                Inline::LineBreak,
                Inline::Text("Fourth line after break with Chapter\u{00A0}IX intact.".into()),
            ])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let layout = LayoutSpec {
        include_title_page: false,
        drop_cap: DropCapStyle::Typographic {
            font_family: None,
            lines: 3,
            gap_mm: 2.0,
        },
        ..LayoutSpec::default()
    };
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
        imposition: ImpositionSpec {
            printer_checked: true,
            ..Default::default()
        },
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };

    let nodes = vec![&work.tree[0]];
    let typst_src = generate_typst_source(&work, &book, &nodes, &HashMap::new(), &BTreeMap::new());
    assert!(
        typst_src.contains("#quire-dropcap("),
        "expected drop-cap emission in Typst source"
    );
    assert!(
        typst_src.contains("none, "),
        "expected <br/> line-break tokens in #quire-dropcap call: {typst_src}"
    );
    assert!(
        typst_src.contains("(\"Mr.\u{00A0}Darcy,\""),
        "expected NBSP token kept atomic beside drop cap: {typst_src}"
    );
    assert!(
        typst_src.contains("(\"Chapter\u{00A0}IX\""),
        "expected NBSP token kept atomic below drop cap: {typst_src}"
    );

    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &BTreeMap::new(),
        &book.imposition,
    )
    .expect("compile drop-cap with <br/> and NBSP");
    assert!(
        diag.warnings.is_empty(),
        "expected zero warnings compiling drop-cap with <br/> and NBSP, got: {:?}",
        diag.warnings
    );

    let min_y = layout.margin_top_mm * MM_TO_PT - 2.0;
    let max_y = (layout.trim_height_mm - layout.margin_bottom_mm) * MM_TO_PT + 2.0;
    let lines = common::extract_frame_lines(&doc.pages()[0].frame, min_y, max_y);
    let find_line = |needle: &str| {
        lines
            .iter()
            .find(|l| l.text.contains(needle))
            .unwrap_or_else(|| panic!("missing line containing {needle:?} in {lines:?}"))
    };

    let line1 = find_line("irst line beside cap,");
    let line2 = find_line("Second line");
    let line3 = find_line("Third line beside");
    let body_end = find_line("body.");
    let line4 = find_line("Fourth line");

    assert!(
        line1.y_pt + 2.0 < line2.y_pt
            && line2.y_pt + 2.0 < line3.y_pt
            && line3.y_pt + 2.0 < body_end.y_pt
            && body_end.y_pt + 2.0 < line4.y_pt,
        "expected strictly increasing baselines across <br/> breaks: l1={line1:?}, l2={line2:?}, l3={line3:?}, body_end={body_end:?}, l4={line4:?}"
    );
    assert!(
        !line1.text.contains("Second"),
        "line 1 must break before 'Second': {line1:?}"
    );
    assert!(
        line2.text.contains("Mr.")
            && line2.text.contains("Darcy,")
            && !line2.text.contains("Third"),
        "line 2 must keep Mr. NBSP Darcy together and break before 'Third': {line2:?}"
    );
    assert!(
        !body_end.text.contains("Fourth"),
        "rest paragraph must break before 'Fourth': {body_end:?}"
    );
    assert!(
        line4.text.contains("Chapter") && line4.text.contains("IX"),
        "line 4 must keep Chapter NBSP IX together: {line4:?}"
    );
}

/// The typographic cap size divides by the measured height of `H` in the cap font; a font whose
/// `H` measures no height takes a fixed cap-height ratio instead of dividing by zero.
#[test]
fn drop_cap_size_never_divides_by_a_zero_cap_height() {
    use std::collections::HashMap;

    use quire_core::typeset::generate_typst_source;

    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Opening words beside the cap.".into(),
            )])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let book = PhysicalBook {
        id: 1,
        title: "Caps".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: TocConfig::default(),
        layout: LayoutSpec {
            drop_cap: DropCapStyle::Typographic {
                font_family: None,
                lines: 3,
                gap_mm: 2.0,
            },
            ..LayoutSpec::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };
    let src = generate_typst_source(
        &work,
        &book,
        &[&work.tree[0]],
        &HashMap::new(),
        &BTreeMap::new(),
    );
    assert!(src.contains("#quire-dropcap("), "{src}");
    let divisions: Vec<&str> = src.lines().filter(|l| l.contains("/ probe")).collect();
    assert!(!divisions.is_empty(), "{src}");
    for line in divisions {
        assert!(
            line.contains("if probe > 0pt"),
            "unguarded division: {line}"
        );
    }
}
