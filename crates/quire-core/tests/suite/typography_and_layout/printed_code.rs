use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::model::{
    AssetStore, Block, ChapterOverride, Inline, LiteraryNode, NodeId, NodeKind, PageNumberPosition,
    Project, Work, WorkMetadata, preformatted_inlines,
};
use quire_core::typeset::{
    MemoryProfile, PreviewFormat, compile_book, new_library, preview_chapter_window,
};

use crate::common;

fn book_with_code(lines: &[String]) -> Work {
    let chapter = |id, block| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks: vec![block],
        children: vec![],
    };
    Work {
        metadata: WorkMetadata {
            title: "Lines".into(),
            language: Some("en".into()),
            ..Default::default()
        },
        tree: vec![
            chapter(
                1,
                Block::paragraph(vec![Inline::Text(
                    "CodeStart Éclair début EXTENSION𠀀 prev 中".into(),
                )]),
            ),
            chapter(
                2,
                Block::Preformatted {
                    content: preformatted_inlines(lines),
                    language: None,
                },
            ),
        ],
        ..Default::default()
    }
}

fn wide_lines(warnings: &[StructuredWarning]) -> Option<(usize, usize, f64, f64, &str)> {
    warnings.iter().find_map(|w| match &w.detail {
        Some(WarningDetail::PreformattedLinesExceedMeasure {
            count,
            widest_mm,
            measure_mm,
            sample,
        }) => Some((
            w.page.unwrap(),
            *count,
            *widest_mm,
            *measure_mm,
            sample.as_deref().unwrap(),
        )),
        _ => None,
    })
}

fn missing_code(warnings: &[StructuredWarning]) -> Option<(usize, usize, &str)> {
    warnings.iter().find_map(|w| match &w.detail {
        Some(WarningDetail::MonospaceFontMissingGlyphs { count, samples, .. }) => {
            Some((w.page.unwrap(), *count, samples.as_str()))
        }
        _ => None,
    })
}

#[test]
fn code_pages_follow_each_printed_fragment_even_when_prose_repeats_the_text() {
    let fonts = common::load_test_font().unwrap();
    let mut lines = vec!["CodeStart".into(), format!("Early {}", "WW ".repeat(16))];
    let filler = || (0..36).map(|i| format!("duplicate {i:02}"));
    lines.extend(filler());
    lines.push(format!(
        "\tÉclair début {} EXTENSION𠀀 END",
        "AVATAR ".repeat(120)
    ));
    lines.extend(filler());
    lines.push("Last    𠀀  中 中".into());
    let mut work = book_with_code(&lines);
    let code = work.tree[1].blocks.pop().unwrap();
    work.tree[1]
        .blocks
        .push(Block::BlockQuote(vec![Block::BlockQuote(vec![code])]));
    let mut book = Project::from_work(work.clone()).volumes.remove(0);
    let layout = &mut book.layout;
    layout.trim_width_mm = 105.;
    layout.trim_height_mm = 120.;
    layout.margin_inner_mm = 12.;
    layout.margin_outer_mm = 12.;
    layout.running_headers = true;
    layout.page_number_position = PageNumberPosition::TopOuter;
    layout.monospace_font = Some("Liberation Serif".into());
    layout.include_title_page = true;

    let assets = AssetStore::default();
    let compiled = compile_book(&work, &book, &fonts, &assets, &book.imposition).unwrap();
    let warnings = &compiled.diagnostics.structured_warnings;
    let chapter = &compiled.diagnostics.chapters[1];
    let (page, count, width, column, sample) = wide_lines(warnings).unwrap();
    assert_eq!((count, column), (2, 57.));
    assert!(sample.starts_with("Éclair début AVATAR") && sample.ends_with('…'));
    let (missing, distinct, glyphs) = missing_code(warnings).unwrap();
    assert_eq!(distinct, 2);
    assert!(glyphs.contains("U+20000") && glyphs.contains("U+4E2D"));
    assert!(chapter.start_page < page && page + 1 < missing && missing < chapter.end_page);
    assert!(warnings.iter().any(|w| matches!(
        w.detail,
        Some(WarningDetail::MonospaceFontNotFixedPitch { .. })
    ) && w.page == Some(chapter.start_page)));
    if let Some(text) = common::pdftotext(&compiled.pdf_bytes, &["-layout"]) {
        let pages: Vec<_> = text.split('\x0c').collect();
        for (at, marker) in [
            (chapter.start_page, "CodeStart"),
            (page, "Éclair"),
            (missing, "EXTENSION"),
        ] {
            assert!(pages[at - 1].contains(marker), "{marker} on page {at}");
        }
    }

    let library = new_library();
    for offset in 0..chapter.page_span {
        let preview = preview_chapter_window(
            &work,
            &book,
            &work.tree[1],
            &fonts,
            &library,
            &assets,
            &Default::default(),
            1,
            offset,
            PreviewFormat::Pdf,
            MemoryProfile::Fast,
        )
        .unwrap();
        let shown = &preview.structured_warnings;
        let at = chapter.start_page + offset;
        let wide = wide_lines(shown);
        assert_eq!(
            wide.is_some(),
            offset == 0 || (page..=missing).contains(&at)
        );
        if let Some((here, count, measured, _, snippet)) = wide {
            assert_eq!((here, count), (offset + 1, 1));
            if at >= page {
                assert_eq!(
                    measured, width,
                    "a fragment represents the whole source line"
                );
            }
            if let Some(text) = common::pdftotext(preview.pdf_bytes.as_ref().unwrap(), &["-layout"])
            {
                assert!(text.contains(snippet.split_whitespace().next().unwrap()));
            }
        }
        let glyph = missing_code(shown);
        assert_eq!(glyph.is_some(), at == missing || at == chapter.end_page);
        if let Some((here, distinct, samples)) = glyph {
            assert_eq!(here, offset + 1);
            assert_eq!(distinct, if at == missing { 1 } else { 2 });
            assert!(samples.contains("U+20000"));
            assert_eq!(samples.contains("U+4E2D"), at == chapter.end_page);
        }
    }
}

#[test]
fn code_width_follows_kerning_tracking_and_the_selected_volume() {
    let fonts = common::load_test_font().unwrap();
    let pair = "AV".repeat(20);
    let work = book_with_code(std::slice::from_ref(&pair));
    let mut book = Project::from_work(work.clone()).volumes.remove(0);
    book.layout.include_title_page = false;
    for family in [None, Some("Unavailable".to_owned())] {
        book.layout.monospace_font = family.clone();
        for (id, trim, tracking, wrapped) in [
            (1, 125., 0., false),
            (2, 125., 0., false),
            (2, 135., 0.2, true),
            (2, 142.6, 0.2, true),
            (2, 142.65, 0.2, true),
            (2, 142.7, 0.2, false),
            (2, 135., 0., false),
        ] {
            book.node_ids = vec![NodeId(id)];
            book.layout.trim_width_mm = trim;
            book.layout.chapter_overrides.insert(
                NodeId(2),
                ChapterOverride {
                    tracking_em: tracking,
                    ..Default::default()
                },
            );
            let result = compile_book(
                &work,
                &book,
                &fonts,
                &AssetStore::default(),
                &book.imposition,
            )
            .unwrap();
            let warnings = &result.diagnostics.structured_warnings;
            let wide = wide_lines(warnings);
            assert_eq!(wide.is_some(), wrapped, "{trim}, {tracking}");
            if let Some((page, count, width, column, sample)) = wide {
                assert_eq!((page, count, sample), (1, 1, pair.as_str()));
                assert!(width > column);
            }
            let note = warnings.iter().find(|warning| {
                matches!(
                    warning.detail,
                    Some(
                        WarningDetail::PreformattedWithoutMonospaceFont
                            | WarningDetail::MonospaceFontFallback { .. }
                    )
                )
            });
            assert_eq!(note.is_some(), id == 2);
            if let Some(note) = note {
                assert_eq!(note.page, Some(1));
                assert_eq!(note.is_informational(), family.is_none());
            }
            if id == 2
                && let Some(text) = common::pdftotext(&result.pdf_bytes, &["-layout"])
            {
                assert_eq!(text.contains(&pair), !wrapped, "{text}");
            }
        }
    }
}

#[test]
fn code_width_matches_the_unwrapped_printed_line_across_tab_breaks() {
    use quire_core::model::MM_TO_PT;
    use quire_core::typeset::compile_document_with_library;

    let fonts = common::load_test_font().unwrap();
    let work = book_with_code(&[format!("{}end", "field\t\t".repeat(7))]);
    let mut book = Project::from_work(work.clone()).volumes.remove(0);
    book.node_ids = vec![NodeId(2)];
    book.layout.include_title_page = false;
    let library = new_library();
    for tracking_em in [0., 0.1] {
        book.layout.chapter_overrides.insert(
            NodeId(2),
            ChapterOverride {
                tracking_em,
                ..Default::default()
            },
        );
        let mut unwrapped: Option<f64> = None;
        for trim in [250., 105., 125.] {
            book.layout.trim_width_mm = trim;
            let (document, diagnostics, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &AssetStore::default(),
                &Default::default(),
                &book.imposition,
            )
            .unwrap();
            let lines = common::extract_frame_lines(&document.pages()[0].frame, 0., f64::MAX);
            let first = lines
                .iter()
                .find(|line| line.text.contains("field"))
                .unwrap();
            let warning = wide_lines(&diagnostics.structured_warnings);
            if let Some(width) = unwrapped {
                assert!(!first.text.contains("end"));
                let (_, count, measured, _, _) = warning.unwrap();
                assert_eq!(count, 1);
                assert!(
                    (measured - width).abs() <= 0.05,
                    "{measured} mm vs {width} mm"
                );
            } else {
                assert!(first.text.contains("end"));
                assert!(warning.is_none());
                unwrapped = Some((first.max_x_pt - first.min_x_pt) / MM_TO_PT);
            }
        }
    }
}
