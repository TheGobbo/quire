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
