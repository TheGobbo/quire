//! A book that leaves Quire as a file and comes back loses nothing without saying so.
//!
//! Every format a book can leave as and return from (`.quire`, EPUB, Word, Markdown) is checked
//! on made-up books that hold every feature, against four rules: one trip loses only what the
//! format cannot hold (and says so), a second trip changes nothing, a chain of formats loses no
//! more than its weakest hop, and replacing the manuscript with Quire's own export keeps the
//! book. Typst source is export only, and an imported PDF is fixed pages, so neither comes back.
//! `corpus_books_keep_the_round_trip_guarantee` runs the same rules over a local corpus.

mod audit;
mod books;
mod corpus;
mod invariants;
mod limits;
mod trip;

use std::sync::OnceLock;

use audit::Audit;
use quire_core::diagnostics::{StructuredWarning, WarningDetail};
use quire_core::model::{PageDirection, SourceWritingMode};
use quire_core::policy::MAX_DOCX_RELATIONSHIPS;
use quire_core::testkit::book_diff::assert_same_book;
use trip::{Chapters, Format};

/// Audits run once and are shared, because each one exports and imports a book many times.
fn audits() -> &'static [(&'static str, Audit)] {
    static AUDITS: OnceLock<Vec<(&'static str, Audit)>> = OnceLock::new();
    AUDITS.get_or_init(|| {
        books::all()
            .into_iter()
            .map(|(name, book)| (name, audit::audit(&book)))
            .collect()
    })
}

#[track_caller]
fn assert_none(rule: fn(&Audit) -> Vec<String>) {
    let mut found = Vec::new();
    for (name, audit) in audits() {
        found.extend(
            invariants::failures(audit)
                .into_iter()
                .map(|v| format!("{name}: {v}")),
        );
        found.extend(rule(audit).into_iter().map(|v| format!("{name}: {v}")));
    }
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
fn one_trip_loses_only_what_the_format_cannot_hold() {
    assert_none(invariants::one_trip_loses_only_what_the_format_cannot_hold);
}

#[test]
fn second_trip_changes_nothing() {
    assert_none(invariants::second_trip_changes_nothing);
}

#[test]
fn chains_lose_no_more_than_their_weakest_hop() {
    assert_none(invariants::chains_lose_no_more_than_their_weakest_hop);
}

#[test]
fn replacing_with_own_export_keeps_the_book() {
    assert_none(invariants::replacing_with_own_export_keeps_the_book);
}

/// The pages, running heads and labels that a book layout adds are not in the manuscript, so the
/// file comes back as the clean one does, with the same warnings.
#[test]
fn a_book_layout_comes_back_as_the_clean_file_does() {
    for (name, book) in books::all() {
        for chapters in [Chapters::Printed, Chapters::All] {
            let [clean, laid_out] = [Format::Docx, Format::DocxBook]
                .map(|format| trip::chain(&book, &[format], chapters).project);
            let (clean, laid_out) = (
                clean.work().expect("literary"),
                laid_out.work().expect("literary"),
            );
            assert_same_book(clean, laid_out);
            assert_eq!(
                laid_out.structured_import_warnings, clean.structured_import_warnings,
                "{name} {chapters:?}"
            );
        }
    }
}

/// A book layout whose page numbering starts at a later chapter splits its Word Contents into two
/// `TOC \f` fields (`P` without page numbers, `C` with live numbers) and tags headings with `TC`
/// fields; re-importing it must drop both fields cleanly without leaking text or warnings.
#[test]
fn a_split_toc_book_layout_round_trips_as_clean_docx() {
    use quire_core::model::{PageNumberPosition, PageNumberStart};

    for (name, mut book) in books::all() {
        book.volumes[0].toc.enabled = true;
        let layout = &mut book.volumes[0].layout;
        layout.page_number_position = PageNumberPosition::BottomOuter;
        layout.page_number_start = PageNumberStart::FirstChapter;
        layout.page_number_first = 240;
        let [clean, laid_out] = [Format::Docx, Format::DocxBook]
            .map(|format| trip::chain(&book, &[format], Chapters::Printed).project);
        let (clean, laid_out) = (
            clean.work().expect("literary"),
            laid_out.work().expect("literary"),
        );
        assert_same_book(clean, laid_out);
        assert_eq!(
            laid_out.structured_import_warnings, clean.structured_import_warnings,
            "{name} split-TOC even-start"
        );
    }
}

/// The largest Word file that an export writes is one that an import reads whole.
#[test]
fn a_word_file_at_the_relationship_limit_brings_every_picture_back() {
    // Styles, numbering, settings and footnotes take the other four.
    let count = u32::try_from(MAX_DOCX_RELATIONSHIPS - 4).expect("a small limit");
    let book = books::of_pictures(count);
    let trip = trip::chain(&book, &[Format::Docx], Chapters::Printed);
    let back = trip.project.work().expect("literary");
    assert_same_book(book.work().expect("literary"), back);
    let reported = &back.structured_import_warnings;
    assert!(
        reported.iter().all(StructuredWarning::is_informational),
        "{reported:?}"
    );
}

/// What the writer typed as text is never read as a scene break. Markdown has no mark that tells
/// the two apart.
#[test]
fn a_paragraph_of_ornaments_stays_text_beside_the_scene_breaks() {
    let book = books::ornament_paragraphs();
    for format in Format::ALL {
        if format != Format::Markdown {
            let trip = trip::chain(&book, &[format], Chapters::Printed);
            assert_same_book(
                book.work().expect("literary"),
                trip.project.work().expect("literary"),
            );
        }
    }
}

/// Right-to-left text starts bound on the right in every format, also when the file binds it on
/// the left. The import says so, and the next file names the side that the book now has. Text that
/// runs another way keeps its side without a warning.
#[test]
fn a_left_binding_against_right_to_left_text_is_reported_by_every_import() {
    use PageDirection::{Ltr, Rtl};

    for (language, writing_mode, side) in [
        ("ar", SourceWritingMode::HorizontalRtl, Rtl),
        ("ja", SourceWritingMode::VerticalRl, Ltr),
        ("en", SourceWritingMode::HorizontalLtr, Ltr),
    ] {
        let mut book = books::bound_on(Ltr, language, writing_mode);
        book.volumes[0].layout.page_direction = Ltr;
        book.volumes[0].imposition.page_direction = Ltr;
        for format in Format::MANUSCRIPT {
            let mut project = book.clone();
            for conflicts in [usize::from(side == Rtl), 0] {
                project = trip::chain(&project, &[format], Chapters::Printed).project;
                let reported = project
                    .work()
                    .expect("literary")
                    .structured_import_warnings
                    .iter()
                    .filter(|w| w.detail == Some(WarningDetail::EpubRtlDirectionConflict))
                    .count();
                assert_eq!(reported, conflicts, "{language} {}", format.name());
                let volume = &project.volumes[0];
                assert_eq!(volume.layout.page_direction, side, "{language}");
                assert_eq!(volume.imposition.page_direction, side, "{language}");
            }
        }
    }
}

#[test]
fn every_declared_limit_still_happens() {
    let (_, audit) = audits()
        .iter()
        .find(|(name, _)| *name == books::EVERY_FEATURE)
        .expect("every-feature book");
    let found = invariants::every_limit_still_happens(audit);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

#[test]
#[ignore = "needs the local corpus: set QUIRE_CORPUS_DIR"]
fn corpus_books_keep_the_round_trip_guarantee() {
    corpus::run();
}
