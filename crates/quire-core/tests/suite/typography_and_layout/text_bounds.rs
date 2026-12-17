use quire_core::diagnostics::{StructuredWarning, WarningCode, WarningDetail};
use quire_core::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, Block, ChapterLabelMode,
    ChapterStart, Inline, LiteraryNode, NodeId, NodeKind, PageDirection, PageNumberPosition, Work,
    WorkMetadata,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::typeset::{PreviewFormat, PreviewPageKind};

use crate::common;

fn book() -> QuireSession {
    book_with_blocks(vec![Block::paragraph(vec![Inline::Text(
        "A distant light.".into(),
    )])])
}

fn book_with_blocks(blocks: Vec<Block>) -> QuireSession {
    let work = Work {
        metadata: WorkMetadata {
            title: "At sea".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Beacon".into(),
            blocks,
            children: vec![],
        }],
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();
    session.add_shared_fonts(&common::load_test_font().unwrap());
    session
        .set_typography(
            1,
            TypographyPatch {
                include_title_page: Some(false),
                chapter_start: Some(ChapterStart::NextPage),
                ..Default::default()
            },
        )
        .unwrap();
    session
}

fn issues(warnings: &[StructuredWarning]) -> Vec<(usize, WarningCode, &str)> {
    warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(
                WarningDetail::TextOutsideTrim { sample, .. }
                | WarningDetail::ChapterFolioOverlap { sample, .. },
            ) => Some((w.page.expect("physical page"), w.code, sample.as_str())),
            _ => None,
        })
        .collect()
}

fn narrow_book(width: f64, blocks: Vec<Block>) -> QuireSession {
    let mut session = book_with_blocks(blocks);
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(width),
                trim_height_mm: Some(105.),
                margin_inner_mm: Some(12.),
                margin_outer_mm: Some(12.),
                font_size_pt: Some(12.),
                hyphenate: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    session
}

fn margin_lines(warnings: &[StructuredWarning]) -> Vec<(usize, &str)> {
    warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(WarningDetail::LineOverflow {
                page,
                clipped,
                snippet,
                ..
            }) => {
                assert!(!clipped, "advances alone cannot establish trim loss");
                Some((*page, snippet.as_str()))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn margin_advice_and_trim_loss_are_distinct_even_when_ink_and_advance_disagree() {
    let plain = "Donaudampfschifffahrtsgesellschaftskapitän.";
    let italic = "Unabhängigkeitsbewegungsbrief";
    for (width, text, emphasis, margin, clipped) in [
        (105., plain, false, false, false),
        (95., plain, false, true, false),
        // In 12 pt Liberation Serif the final period's advance ends at
        // 88.37 mm but its ink stops at 88.11 mm.
        (88.3, plain, false, true, false),
        (74., plain, false, false, true),
        // The italic f reaches 68.22 mm on a 67.73 mm advance.
        (67.8, italic, true, false, true),
    ] {
        let mut run = Inline::Text(text.into());
        if emphasis {
            run = Inline::Emphasis(vec![run]);
        }
        let mut session = narrow_book(width, vec![Block::paragraph(vec![run])]);
        let compiled = session.compile_and_inspect(1).unwrap();
        let preview = session
            .preview_chapter_window(1, Some(NodeId(1)), 1, 0, false, PreviewFormat::Pdf)
            .unwrap();
        for warnings in [&compiled.structured_warnings, &preview.structured_warnings] {
            assert_eq!(
                margin_lines(warnings),
                margin.then_some((1, text)).as_slice(),
                "{width}"
            );
            let loss = clipped.then_some((1, WarningCode::TextOutsideTrim, text));
            assert_eq!(issues(warnings), loss.as_slice(), "{width}");
        }
        assert_eq!(
            unless_clipped(session.ensure_print_ready(1)).is_none(),
            clipped
        );
    }
}

#[test]
fn a_clipped_run_preserves_other_margin_advice_only_on_the_pages_shown() {
    let clipped = "Donaudampfschifffahrtsgesellschaftskapitän";
    let ordinary = "Antidisestablishmentarianism";
    let paragraph = |s: &str| Block::paragraph(vec![Inline::Text(s.into())]);
    let mut blocks = vec![paragraph(clipped), paragraph(ordinary)];
    blocks.extend((0..20).map(|_| paragraph("A distant light.")));
    let mut session = narrow_book(74., blocks);
    let compiled = session.compile_and_inspect(1).unwrap();
    assert!(compiled.total_pages > 1);
    let first = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 0, false, PreviewFormat::Svg)
        .unwrap();
    for warnings in [&compiled.structured_warnings, &first.structured_warnings] {
        assert_eq!(
            issues(warnings),
            [(1, WarningCode::TextOutsideTrim, clipped)]
        );
        assert_eq!(margin_lines(warnings), [(1, ordinary)]);
    }
    let last = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 1000, false, PreviewFormat::Pdf)
        .unwrap();
    assert!(issues(&last.structured_warnings).is_empty());
    assert!(margin_lines(&last.structured_warnings).is_empty());
}

#[test]
fn only_printed_heading_ink_crossing_trim_or_folio_is_reported() {
    use PageNumberPosition::{BottomCenter, BottomOuter, TopOuter};
    use WarningCode::{ChapterFolioOverlap, TextOutsideTrim};
    let mut session = book();
    for (width, height, sink, size, position, expected) in [
        (74., 105., 90., 15., BottomCenter, Some(TextOutsideTrim)),
        (90., 120., 100., 20., BottomCenter, Some(TextOutsideTrim)),
        (
            105.,
            148.,
            120.,
            15.,
            BottomCenter,
            Some(ChapterFolioOverlap),
        ),
        (105., 148., 115., 36., TopOuter, Some(ChapterFolioOverlap)),
        // Same vertical band, but the outer folio clears the centered title.
        (105., 148., 120., 15., BottomOuter, None),
        (148., 210., 120., 36., BottomCenter, None),
        (74., 105., 14., 15., TopOuter, None),
    ] {
        session
            .set_typography(
                1,
                TypographyPatch {
                    trim_width_mm: Some(width),
                    trim_height_mm: Some(height),
                    chapter_top_space_mm: Some(sink),
                    chapter_title_size_pt: Some(size),
                    page_number_position: Some(position),
                    ..Default::default()
                },
            )
            .unwrap();
        let expected: Vec<_> = expected
            .into_iter()
            .map(|code| (1, code, "Beacon"))
            .collect();
        let compiled = session.compile_and_inspect(1).unwrap();
        assert_eq!(
            issues(&compiled.structured_warnings),
            expected,
            "{width}×{height} {position:?}"
        );
        let preview = session
            .preview_chapter_window(1, Some(NodeId(1)), 3, 0, false, PreviewFormat::Svg)
            .unwrap();
        assert_eq!(issues(&preview.structured_warnings), expected);
    }
}

#[test]
fn heading_labels_and_titles_can_collide_with_folios_on_different_pages() {
    let mut session = book();
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(105.),
                trim_height_mm: Some(148.),
                chapter_top_space_mm: Some(120.),
                chapter_label_mode: Some(ChapterLabelMode::LabeledNumber),
                ..Default::default()
            },
        )
        .unwrap();
    let compiled = session.compile_and_inspect(1).unwrap();
    assert_eq!(
        issues(&compiled.structured_warnings),
        [
            (1, WarningCode::ChapterFolioOverlap, "CHAPTER 1"),
            (2, WarningCode::ChapterFolioOverlap, "Beacon"),
        ]
    );
    let preview = session
        .preview_chapter_window(1, Some(NodeId(1)), 1, 1, false, PreviewFormat::Pdf)
        .unwrap();
    assert_eq!(
        issues(&preview.structured_warnings),
        [(2, WarningCode::ChapterFolioOverlap, "Beacon")]
    );
}

fn insert(kind: AddedPageKind, text: &str) -> AddedPage {
    AddedPage {
        id: kind.as_str().into(),
        kind,
        name: kind.default_name().into(),
        position: AddedPagePosition::BeforeTitle,
        starts_on: AddedPageStart::NextPage,
        text: Some(text.into()),
        heading: None,
        source: None,
        asset_id: None,
        framing: Default::default(),
        list_in_contents: true,
        enabled: true,
    }
}

#[test]
fn single_page_inserts_report_actual_clipping_at_either_edge_in_previews_and_books() {
    use AddedPageKind::{Credits, Dedication, Epigraph, HalfTitle};
    use PageDirection::{Ltr, Rtl};
    let mut session = book();
    for (width, height, direction, count, clipped) in [
        (148., 210., Ltr, 43, &[1, 2, 3][..]),
        (105., 148., Rtl, 33, &[1, 2, 3, 4][..]),
        (74., 105., Ltr, 24, &[1, 2, 3, 4][..]),
        (148., 210., Ltr, 10, &[][..]),
    ] {
        let text = (1..=count)
            .map(|i| format!("Token{i:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let inserts = [HalfTitle, Dedication, Epigraph, Credits].map(|kind| insert(kind, &text));
        session
            .set_typography(
                1,
                TypographyPatch {
                    trim_width_mm: Some(width),
                    trim_height_mm: Some(height),
                    page_direction: Some(direction),
                    added_pages: Some(inserts.to_vec()),
                    ..Default::default()
                },
            )
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        let warnings = issues(&compiled.structured_warnings);
        assert_eq!(warnings.iter().map(|w| w.0).collect::<Vec<_>>(), clipped);
        assert_eq!(compiled.chapters[0].start_page, 5);
        for (idx, page) in inserts.iter().enumerate() {
            let marker = &compiled.special_pages[idx];
            assert_eq!(marker.added_page_id.as_deref(), Some(page.id.as_str()));
            assert_eq!(marker.page, idx + 1);
            let expected: Vec<_> = warnings
                .iter()
                .filter(|w| w.0 == marker.page)
                .map(|w| (1, WarningCode::TextOutsideTrim, w.2))
                .collect();
            for format in [PreviewFormat::Svg, PreviewFormat::Pdf] {
                let preview = session
                    .preview_chapter_with_selector(
                        1,
                        None,
                        1,
                        0,
                        false,
                        format,
                        Some(PreviewPageKind::AddedPage),
                        Some(&page.id),
                    )
                    .unwrap();
                assert_eq!(preview.total_chapter_pages, 1);
                assert_eq!(issues(&preview.structured_warnings), expected);
            }
        }
        if count == 43 {
            assert_eq!(
                warnings[1].2, "Token030",
                "detect the first partially clipped line"
            );
        } else if clipped.contains(&4) {
            assert_eq!(warnings[3].2, "Token001", "credits grow upward");
        }
    }
}

/// Where the ink of a laid-out page sits: past the trim, or only outside the text area between
/// the top and bottom margins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InsertInk {
    Inside,
    InMargin,
    PastTrim,
}

fn insert_ink(page: &typst_layout::Page, top_mm: f64, bottom_mm: f64) -> InsertInk {
    use typst::layout::{Abs, Frame, FrameItem, Point, Transform};

    fn walk(frame: &Frame, transform: Transform, out: &mut Vec<(Point, Point)>) {
        for (pos, item) in frame.items() {
            let local = transform.pre_concat(Transform::translate(pos.x, pos.y));
            match item {
                FrameItem::Group(group) => {
                    walk(&group.frame, local.pre_concat(group.transform), out)
                }
                FrameItem::Text(run) if !run.text.trim().is_empty() => {
                    let face = run.font.ttf();
                    let unit = run.size / run.font.units_per_em();
                    let mut pen = Abs::zero();
                    for glyph in &run.glyphs {
                        let x = pen + glyph.x_offset.at(run.size);
                        pen += glyph.x_advance.at(run.size);
                        let Some(b) = face.glyph_bounding_box(ttf_parser::GlyphId(glyph.id)) else {
                            continue;
                        };
                        let corner = |gx: i16, gy: i16| {
                            Point::new(x + unit * f64::from(gx), -unit * f64::from(gy))
                                .transform(local)
                        };
                        let a = corner(b.x_min, b.y_max);
                        let c = corner(b.x_max, b.y_min);
                        out.push((a.min(c), a.max(c)));
                    }
                }
                _ => {}
            }
        }
    }

    let mut ink = Vec::new();
    walk(&page.frame, Transform::identity(), &mut ink);
    let size = page.frame.size();
    let (top, bottom) = (Abs::mm(top_mm), size.y - Abs::mm(bottom_mm));
    if ink.iter().any(|(min, max)| {
        min.x < Abs::zero() || min.y < Abs::zero() || max.x > size.x || max.y > size.y
    }) {
        InsertInk::PastTrim
    } else if ink.iter().any(|(min, max)| min.y < top || max.y > bottom) {
        InsertInk::InMargin
    } else {
        InsertInk::Inside
    }
}

fn added_page_overflows(warnings: &[StructuredWarning]) -> Vec<(usize, &str, AddedPageKind)> {
    warnings
        .iter()
        .filter_map(|w| match &w.detail {
            Some(WarningDetail::AddedPageTextOverflow {
                added_page_id,
                page_kind,
                ..
            }) => Some((
                w.page.expect("physical page"),
                added_page_id.as_str(),
                *page_kind,
            )),
            _ => None,
        })
        .collect()
}

/// Text of any length up to the limit, at any page size, margin, font size, binding side, and
/// writing direction: an added page whose ink stays inside its text area gets no warning, and one
/// whose ink leaves it gets exactly one, the trim warning when the ink also passes the trim.
#[test]
fn added_page_text_is_inside_its_text_area_or_reported_exactly_once() {
    use AddedPageKind::{Credits, Dedication, Epigraph, HalfTitle};
    use quire_core::impose::ImpositionSpec;
    use quire_core::model::{
        LayoutSpec, PhysicalBook, TextDirection, TocConfig, bounds::MAX_ADDED_PAGE_TEXT_CHARS,
    };
    use quire_core::typeset::{compile_document_with_library, new_library};

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let words = [
        "for", "the", "first", "readers", "who", "stayed", "until", "morning", "and", "light",
    ];
    let mut seed = 0x2545_f491_u64;
    let mut next = |n: usize| {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        usize::try_from(seed >> 33).unwrap() % n
    };
    let mut seen = [0; 3];
    // Every few characters, so many pages end close to the bottom of the text area.
    let mut lengths: Vec<usize> = (0..300).map(|i| 1 + i * 7).collect();
    lengths.push(MAX_ADDED_PAGE_TEXT_CHARS);
    for len in lengths {
        let mut text = String::new();
        while text.chars().count() < len {
            let word = words[next(words.len())];
            if !text.is_empty() {
                text.push(if next(9) == 0 { '\n' } else { ' ' });
            }
            text.push_str(word);
        }
        let text: String = text
            .chars()
            .take(len.min(MAX_ADDED_PAGE_TEXT_CHARS))
            .collect();
        let (width, height) = [
            (74., 105.),
            (105., 148.),
            (127., 203.),
            (148., 210.),
            (210., 297.),
        ][next(5)];
        let (top, bottom) = [(8., 10.), (15., 20.), (22., 30.)][next(3)];
        let mut inserts =
            [HalfTitle, Dedication, Epigraph, Credits].map(|kind| insert(kind, &text));
        inserts[1].heading = Some("For".into());
        inserts[2].source = Some("A letter".into());
        let book = PhysicalBook {
            id: 1,
            title: "At sea".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            toc: TocConfig::default(),
            layout: LayoutSpec {
                trim_width_mm: width,
                trim_height_mm: height,
                margin_top_mm: top,
                margin_bottom_mm: bottom,
                font_size_pt: [9., 11., 14.][next(3)],
                page_direction: [PageDirection::Ltr, PageDirection::Rtl][next(2)],
                text_direction: [TextDirection::Ltr, TextDirection::Rtl][next(2)],
                include_title_page: false,
                added_pages: inserts.to_vec(),
                ..Default::default()
            },
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: 0.1,
        };
        let work = Work {
            metadata: WorkMetadata {
                title: "At sea".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Beacon".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "A distant light.".into(),
                )])],
                children: vec![],
            }],
            ..Default::default()
        };
        let (document, diagnostics, _) = compile_document_with_library(
            &work,
            &book,
            &fonts,
            &library,
            &Default::default(),
            &Default::default(),
            &book.imposition,
        )
        .unwrap();
        let clipped = issues(&diagnostics.structured_warnings);
        let overflows = added_page_overflows(&diagnostics.structured_warnings);
        for marker in &diagnostics.special_pages {
            let Some(id) = marker.added_page_id.as_deref() else {
                continue;
            };
            let kind = inserts.iter().find(|p| p.id == id).unwrap().kind;
            let ink = insert_ink(&document.pages()[marker.page - 1], top, bottom);
            seen[ink as usize] += 1;
            let trim: Vec<_> = clipped.iter().filter(|w| w.0 == marker.page).collect();
            let margin: Vec<_> = overflows.iter().filter(|w| w.0 == marker.page).collect();
            let case = format!("{kind:?} {len} chars on {width}x{height}, margins {top}/{bottom}");
            match ink {
                InsertInk::Inside => assert!(trim.is_empty() && margin.is_empty(), "{case}"),
                InsertInk::PastTrim => assert!(trim.len() == 1 && margin.is_empty(), "{case}"),
                InsertInk::InMargin => {
                    assert!(trim.is_empty(), "{case}");
                    assert_eq!(margin, [&(marker.page, id, kind)], "{case}");
                }
            }
        }
    }
    assert!(
        seen.iter().all(|&n| n > 0),
        "every outcome was tried: {seen:?}"
    );
}

#[test]
fn added_page_text_in_the_margin_is_reported_in_previews_the_book_and_its_sheets() {
    // Long enough for a second signature, which does not hold the added page.
    let paragraph = Block::paragraph(vec![Inline::Text("A distant light. ".repeat(40))]);
    let mut session = book_with_blocks(vec![paragraph; 60]);
    let mut lines = 1;
    let compiled = loop {
        let text = (1..=lines)
            .map(|i| format!("Line{i:03}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut dedication = insert(AddedPageKind::Dedication, &text);
        dedication.list_in_contents = false;
        session
            .set_typography(
                1,
                TypographyPatch {
                    trim_width_mm: Some(105.),
                    trim_height_mm: Some(148.),
                    added_pages: Some(vec![dedication]),
                    ..Default::default()
                },
            )
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        if !added_page_overflows(&compiled.structured_warnings).is_empty() {
            break compiled;
        }
        assert!(issues(&compiled.structured_warnings).is_empty());
        lines += 1;
        assert!(lines < 60, "a dedication this long leaves its text area");
    };
    assert!(issues(&compiled.structured_warnings).is_empty());
    assert_eq!(
        added_page_overflows(&compiled.structured_warnings),
        [(1, "dedication", AddedPageKind::Dedication)]
    );
    // Text in the margin still prints, so it never stops a print.
    session.ensure_print_ready(1).unwrap();
    session.ensure_imposed_print_ready(1, None).unwrap();
    for format in [PreviewFormat::Svg, PreviewFormat::Pdf] {
        let preview = session
            .preview_chapter_with_selector(
                1,
                None,
                1,
                0,
                false,
                format,
                Some(PreviewPageKind::AddedPage),
                Some("dedication"),
            )
            .unwrap();
        assert_eq!(
            added_page_overflows(&preview.structured_warnings),
            [(1, "dedication", AddedPageKind::Dedication)]
        );
    }
    let sheets = session.impose_volume(1).unwrap();
    assert_eq!(added_page_overflows(&sheets.structured_warnings).len(), 1);
    let holding = session
        .compiled_diagnostics(1)
        .unwrap()
        .structured_warnings
        .iter()
        .find_map(|w| match &w.detail {
            Some(WarningDetail::AddedPageTextOverflow { signatures, .. }) => {
                Some(signatures.clone())
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(holding, [1]);
    assert!(sheets.plan.sheets_per_sig.len() > 1);
    for sig in 1..=sheets.plan.sheets_per_sig.len() {
        let file = session.impose_volume_signature(1, Some(sig)).unwrap();
        assert_eq!(
            added_page_overflows(&file.structured_warnings).len(),
            usize::from(holding.contains(&sig)),
            "signature {sig}"
        );
    }
}

#[test]
fn named_previews_report_the_printed_span_and_check_only_rendered_pages() {
    let mut session = book();
    let leaf = AddedPage {
        position: AddedPagePosition::BeforeEnd,
        starts_on: AddedPageStart::Recto,
        text: None,
        list_in_contents: false,
        ..insert(AddedPageKind::BlankLeaf, "")
    };
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(74.),
                trim_height_mm: Some(105.),
                include_title_page: Some(true),
                include_toc: Some(false),
                title: Some("A distant shore ".repeat(16)),
                subtitle: Some(Some("Along the coast ".repeat(16))),
                author_line: Some(Some("W".repeat(60))),
                added_pages: Some(vec![leaf.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let compiled = session.compile_and_inspect(1).unwrap();
    let span = compiled.chapters[0].start_page - 1;
    let clipped = issues(&compiled.structured_warnings);
    assert_eq!(clipped.len(), 1);
    assert!((2..=span).contains(&clipped[0].0));
    for (kind, id, total) in [
        (PreviewPageKind::TitlePage, None, span),
        (PreviewPageKind::AddedPage, Some(leaf.id.as_str()), 2),
    ] {
        for (format, max) in [
            (PreviewFormat::Svg, 1),
            (PreviewFormat::Pdf, 1),
            (PreviewFormat::Svg, total + 1),
            (PreviewFormat::Pdf, total),
        ] {
            let preview = session
                .preview_chapter_with_selector(1, None, max, 0, false, format, Some(kind), id)
                .unwrap();
            let count = match format {
                PreviewFormat::Svg => preview.svgs.len(),
                PreviewFormat::Pdf => {
                    lopdf::Document::load_mem(preview.pdf_bytes.as_ref().unwrap())
                        .unwrap()
                        .get_pages()
                        .len()
                }
            };
            assert_eq!(count, total.min(max));
            assert_eq!(preview.rendered_pages, count);
            assert_eq!(preview.total_chapter_pages, total);
            assert!(!preview.total_pages_estimated);
            assert_eq!(preview.truncated, count < total);
            let expected = if kind == PreviewPageKind::TitlePage && count == total {
                clipped.as_slice()
            } else {
                &[]
            };
            assert_eq!(issues(&preview.structured_warnings), expected);
        }
    }
}

#[test]
fn special_page_text_can_exceed_a_margin_but_must_fit_the_physical_width() {
    let mut session = book();
    for (len, clipped) in [(10, false), (60, true)] {
        let word = "W".repeat(len);
        session
            .set_typography(
                1,
                TypographyPatch {
                    trim_width_mm: Some(74.),
                    trim_height_mm: Some(105.),
                    include_title_page: Some(true),
                    include_end_page: Some(true),
                    title: Some(word.clone()),
                    end_page_title: Some(Some(word)),
                    ..Default::default()
                },
            )
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        let findings = issues(&compiled.structured_warnings);
        assert_eq!(findings.len(), if clipped { 2 } else { 0 });
        for (idx, kind) in [PreviewPageKind::TitlePage, PreviewPageKind::EndPage]
            .into_iter()
            .enumerate()
        {
            let preview = session
                .preview_chapter_with_page_kind(
                    1,
                    None,
                    1,
                    0,
                    false,
                    PreviewFormat::Svg,
                    Some(kind),
                )
                .unwrap();
            let expected: Vec<_> = findings
                .iter()
                .filter(|w| w.0 == compiled.special_pages[idx].page)
                .map(|w| (1, w.1, w.2))
                .collect();
            assert_eq!(issues(&preview.structured_warnings), expected);
            if clipped {
                assert_eq!(
                    expected,
                    [(
                        1,
                        WarningCode::TextOutsideTrim,
                        format!("{}…", "W".repeat(48)).as_str()
                    )]
                );
            }
        }
    }
}

#[test]
fn only_visible_insert_text_counts_when_artwork_replaces_it() {
    use quire_core::model::{AssetId, PageArtworkFit};

    let mut session = book();
    let art = br#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="50"><rect width="300" height="50"/></svg>"#;
    assert!(session.ensure_custom_asset("plate", "image/svg+xml", art.to_vec()));
    let long = "W".repeat(80);
    let mut blank = insert(AddedPageKind::BlankLeaf, &long);
    blank.starts_on = AddedPageStart::Recto;
    blank.list_in_contents = false;
    let mut disabled = insert(AddedPageKind::Credits, &long);
    disabled.enabled = false;
    let mut page = insert(AddedPageKind::Dedication, &long);
    page.framing.fit = PageArtworkFit::Cover;
    for with_art in [true, false] {
        page.asset_id = with_art.then(|| AssetId("plate".into()));
        session
            .set_typography(
                1,
                TypographyPatch {
                    added_pages: Some(vec![blank.clone(), disabled.clone(), page.clone()]),
                    ..Default::default()
                },
            )
            .unwrap();
        let compiled = session.compile_and_inspect(1).unwrap();
        assert_eq!(compiled.chapters[0].start_page, 4);
        let pages: Vec<_> = issues(&compiled.structured_warnings)
            .iter()
            .map(|w| w.0)
            .collect();
        assert_eq!(pages, if with_art { vec![] } else { vec![3] });
    }
}

fn opening_with_issue(code: WarningCode) -> QuireSession {
    let mut session = book();
    let (width, height, sink) = match code {
        WarningCode::TextOutsideTrim => (74., 105., 90.),
        WarningCode::ChapterFolioOverlap => (105., 148., 120.),
        _ => unreachable!(),
    };
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(width),
                trim_height_mm: Some(height),
                chapter_top_space_mm: Some(sink),
                ..Default::default()
            },
        )
        .unwrap();
    session
}

fn unless_clipped<T>(result: Result<T, quire_core::error::SessionError>) -> Option<T> {
    use quire_core::error::{ErrorReason, SessionError};
    match result {
        Ok(value) => Some(value),
        Err(SessionError::Rejected {
            reason: ErrorReason::TextOutsideTrim,
            ..
        }) => None,
        Err(e) => panic!("unexpected print error {e}"),
    }
}

#[test]
fn text_warnings_follow_the_selected_copies_and_print_pass_without_retypesetting() {
    use quire_core::impose::DuplexMode::{BacksOnly, Duplex, FrontsOnly};
    use quire_core::session::ImpositionPatch;

    for code in [
        WarningCode::TextOutsideTrim,
        WarningCode::ChapterFolioOverlap,
    ] {
        let mut session = opening_with_issue(code);
        let clipped = code == WarningCode::TextOutsideTrim;
        let compiled = session.compile_and_inspect(1).unwrap();
        assert_eq!(compiled.total_pages, 2);
        assert_eq!(issues(&compiled.structured_warnings), [(1, code, "Beacon")]);
        let proof = session.compiled_pdf(1).unwrap().to_vec();
        // On a one-sheet folio, slots 1 and 4 print on the front, 2 and 3 on the back.
        let repeated = Some("1,2,2,2,2,1,1,2");
        for (range, pass, affected) in [
            (Some("2"), Duplex, &[][..]),
            (Some("2,1"), FrontsOnly, &[][..]),
            (Some("2,1"), BacksOnly, &[1][..]),
            (repeated, FrontsOnly, &[1][..]),
            (repeated, BacksOnly, &[2][..]),
            (repeated, Duplex, &[1, 2][..]),
            (None, Duplex, &[1][..]),
        ] {
            session
                .set_imposition(
                    1,
                    ImpositionPatch {
                        sheets_per_signature: Some(1),
                        page_range: Some(range.map(str::to_owned)),
                        duplex_mode: Some(pass),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(session.compiled_pdf(1).unwrap(), proof);
            let diagnostics = session.compiled_diagnostics(1).unwrap();
            let signatures =
                diagnostics
                    .structured_warnings
                    .iter()
                    .find_map(|warning| match &warning.detail {
                        Some(
                            WarningDetail::TextOutsideTrim { signatures, .. }
                            | WarningDetail::ChapterFolioOverlap { signatures, .. },
                        ) => Some(signatures.as_slice()),
                        _ => None,
                    });
            assert_eq!(signatures, Some(affected), "{range:?} {pass:?}");
            assert_eq!(
                unless_clipped(session.ensure_print_ready(1)).is_none(),
                clipped
            );
            let sheets = session.impose_volume(1).unwrap();
            let blocked = clipped && !affected.is_empty();
            assert_eq!(
                unless_clipped(session.ensure_imposed_print_ready(1, None)).is_none(),
                blocked
            );
            assert_eq!(
                unless_clipped(session.export_all_signatures_zip(1)).is_none(),
                blocked
            );
            assert_eq!(
                issues(&sheets.structured_warnings).len(),
                usize::from(!affected.is_empty())
            );
            for sig in 1..=sheets.plan.sheets_per_sig.len() {
                let selected = affected.contains(&sig);
                let output = unless_clipped(session.impose_volume_signature(1, Some(sig)));
                assert_eq!(
                    output.is_none(),
                    clipped && selected,
                    "{range:?} {pass:?} signature {sig}"
                );
                if let Some(file) = output {
                    assert_eq!(
                        issues(&file.structured_warnings).len(),
                        usize::from(selected)
                    );
                }
            }
        }
        session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_top_space_mm: Some(14.),
                    ..Default::default()
                },
            )
            .unwrap();
        session.ensure_print_ready(1).unwrap();
        assert!(issues(&session.compiled_diagnostics(1).unwrap().structured_warnings).is_empty());
    }
}

#[test]
fn a_test_print_reports_just_the_page_or_sheet_it_contains() {
    use quire_core::command::{CoreCommand, CoreOutput, ExportTestPrintArgs};

    let mut session = opening_with_issue(WarningCode::TextOutsideTrim);
    for node_id in [None, Some(NodeId(1))] {
        for (page, imposed_sheet, affected) in
            [(1, false, true), (2, false, false), (2, true, true)]
        {
            let CoreOutput::TestPrintPdf {
                structured_warnings,
                ..
            } = session
                .execute(CoreCommand::ExportTestPrint(ExportTestPrintArgs {
                    volume_id: 1,
                    node_id,
                    page,
                    imposed_sheet,
                }))
                .unwrap()
            else {
                panic!("expected a test print");
            };
            assert_eq!(
                issues(&structured_warnings).len(),
                usize::from(affected),
                "{node_id:?} {page} {imposed_sheet}"
            );
        }
    }
    for offset in [1, 9] {
        let preview = session
            .preview_chapter_window(1, Some(NodeId(1)), 1, offset, false, PreviewFormat::Svg)
            .unwrap();
        assert_eq!(preview.page_offset, 1);
        assert!(issues(&preview.structured_warnings).is_empty());
    }
}
