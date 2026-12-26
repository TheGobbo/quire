//! Pre-compile pagination estimates agree with the compiled book on the bundled sample EPUB.

use std::path::Path;

use quire_core::model::{Block, ChapterStart, Inline, TextAlign};
use quire_core::session::{QuireSession, TocPatch, TypographyPatch};
use quire_core::structure::{TocPreviewEntry, estimate_volume_pagination};
use quire_import_epub::EpubImporter;

fn repo_path(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(rel)
}

fn sample_session() -> QuireSession {
    let mut session = QuireSession::new();
    let font = std::fs::read(repo_path("web/public/fonts/LiberationSerif-Regular.ttf"))
        .expect("bundled Liberation Serif");
    session.add_font_bytes(font);
    let epub = std::fs::read(repo_path("web/public/samples/canterville-ghost.epub"))
        .expect("bundled sample EPUB");
    session
        .import_source(&EpubImporter, &epub)
        .expect("import sample EPUB");
    session
}

/// Estimate before compile, compiled facts after, and both TOC previews.
struct Parity {
    estimated_pages: usize,
    estimated_blanks: usize,
    compiled_pages: usize,
    compiled_blanks: usize,
    estimated_toc: Vec<TocPreviewEntry>,
    compiled_toc: Vec<TocPreviewEntry>,
}

fn run_parity(session: &mut QuireSession) -> Parity {
    let before = session.get_volume_settings(1).expect("volume settings");
    let report = session.inspect_structure(0, 40).expect("structure");
    let estimate = &report.volumes[0];
    {
        let project = session.project().expect("project");
        let vol = project.volume(1).expect("volume 1");
        let direct = estimate_volume_pagination(
            project.work().expect("literary work"),
            vol,
            1.0,
            &project.containers_continued_in(1),
            &project.chapter_numbers(),
        );
        assert_eq!(direct.estimated_pages, estimate.estimated_pages);
        assert_eq!(direct.toc_preview, before.toc_preview);
    }
    let diagnostics = session.compile_and_inspect(1).expect("compile");
    let after = session.get_volume_settings(1).expect("volume settings");
    Parity {
        estimated_pages: estimate.estimated_pages,
        estimated_blanks: estimate.estimated_signature_plan.blank_pages,
        compiled_pages: diagnostics.total_pages,
        compiled_blanks: diagnostics.signature_plan.blank_pages,
        estimated_toc: before.toc_preview,
        compiled_toc: after.toc_preview,
    }
}

fn pages(entries: &[TocPreviewEntry]) -> Vec<usize> {
    entries.iter().map(|e| e.page).collect()
}

#[test]
fn sample_epub_estimate_matches_compiled_book_without_toc() {
    let mut session = sample_session();
    let p = run_parity(&mut session);
    assert_eq!(
        (p.estimated_pages, p.estimated_blanks),
        (p.compiled_pages, p.compiled_blanks),
        "no phantom blank verso after the last chapter"
    );
    assert_eq!(
        (p.compiled_pages, p.compiled_blanks),
        (32, 0),
        "the tutorial book fills one 32-page sextodecimo sheet with no blanks"
    );
    assert_eq!(pages(&p.estimated_toc), pages(&p.compiled_toc));
}

#[test]
fn sample_epub_estimate_matches_compiled_book_with_toc() {
    let mut session = sample_session();
    session
        .set_typography(
            1,
            TypographyPatch {
                toc: Some(TocPatch {
                    enabled: Some(true),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .expect("enable TOC");
    let p = run_parity(&mut session);
    assert_eq!(
        (p.estimated_pages, p.estimated_blanks),
        (p.compiled_pages, p.compiled_blanks)
    );
    assert_eq!((p.compiled_pages, p.compiled_blanks), (34, 2));
    assert_eq!(pages(&p.estimated_toc), vec![5, 9, 13, 19, 23, 27, 31]);
    assert_eq!(pages(&p.compiled_toc), vec![5, 9, 13, 19, 23, 27, 31]);
    assert!(p.estimated_toc.iter().all(|e| !e.exact && !e.is_divider));
    assert!(p.compiled_toc.iter().all(|e| e.exact));
    let titles = |v: &[TocPreviewEntry]| v.iter().map(|e| e.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(&p.estimated_toc), titles(&p.compiled_toc));
}

#[test]
fn sample_epub_estimate_matches_compiled_book_for_each_chapter_start() {
    // `SamePage` chapters share pages, so their starts depend on the fractional text estimate
    // and are left to the break-rule tests in `quire-core`.
    for chapter_start in [ChapterStart::NextPage, ChapterStart::Recto] {
        for include_end_page in [false, true] {
            let mut session = sample_session();
            session
                .set_typography(
                    1,
                    TypographyPatch {
                        chapter_start: Some(chapter_start),
                        include_end_page: Some(include_end_page),
                        ..Default::default()
                    },
                )
                .expect("set chapter start");
            let p = run_parity(&mut session);
            assert_eq!(
                p.estimated_pages, p.compiled_pages,
                "{chapter_start:?}, end page {include_end_page}"
            );
            assert_eq!(pages(&p.estimated_toc), pages(&p.compiled_toc));
        }
    }
}

#[test]
fn sample_epub_preserves_chapter_three_placard() {
    let session = sample_session();
    let work = session.project().expect("project").work().expect("work");
    let ch3 = work
        .tree
        .iter()
        .find(|node| node.title == "Chapter III")
        .expect("Chapter III in sample EPUB");
    let intro_idx = ch3
        .blocks
        .iter()
        .position(|block| block.plain_text().contains("he read these fearful words:"))
        .expect("placard lead-in paragraph");
    let placard = ch3.blocks.get(intro_idx + 1).expect("placard block");
    let Block::Paragraph { content, align } = placard else {
        panic!("expected centered paragraph for placard, got {placard:?}");
    };
    assert_eq!(*align, Some(TextAlign::Center));
    assert_eq!(
        content.as_slice(),
        &[
            Inline::Text("YE OTIS GHOSTE".into()),
            Inline::LineBreak,
            Inline::LineBreak,
            Inline::Text("Ye Onlie True and Originale Spook,".into()),
            Inline::LineBreak,
            Inline::Text("Beware of Ye Imitationes.".into()),
            Inline::LineBreak,
            Inline::Text("All others are counterfeite.".into()),
        ]
    );
}
