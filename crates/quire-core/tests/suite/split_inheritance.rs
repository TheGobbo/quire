mod subtitles;

use quire_core::archive::export_project_archive;
use quire_core::error::{ErrorCode, ErrorReason};
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::{
    AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, NodeId, NodeKind, PhysicalBook,
    Project, TocConfig, TocStyle,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::structure::{PhysicalSplitSpec, set_physical_splits_with_pattern};
use serde_json::{Value, from_value, json};

fn partition(ends: &[u32]) -> Vec<PhysicalSplitSpec> {
    let mut start = 1;
    ends.iter()
        .map(|&end| {
            let node_ids = (start..=end).map(NodeId).collect();
            start = end + 1;
            PhysicalSplitSpec {
                title: "Collected stories".into(),
                subtitle: None,
                author_line: None,
                node_ids,
                include_toc: None,
                toc: None,
            }
        })
        .collect()
}

fn bindings(ends: &[u32]) -> QuireSession {
    custom_bindings(*ends.last().unwrap(), partition(ends), None)
}

fn custom_bindings(
    chapters: u32,
    specs: Vec<PhysicalSplitSpec>,
    pattern: Option<&str>,
) -> QuireSession {
    let text = (1..=chapters)
        .map(|n| format!("# Story {n}\n\nText of story {n}.\n\n"))
        .collect::<String>();
    let mut project = Project::from_work(MarkdownImporter.import(text.as_bytes()).unwrap());
    set_physical_splits_with_pattern(&mut project, specs, pattern).unwrap();
    for book in &mut project.volumes {
        let n = book.id;
        book.author_line = Some(format!("Editor {n}"));
        book.toc.title = format!("Stories in book {n}");
        book.layout.font_size_pt = 10.0 + f64::from(n);
        book.layout.leading_pt = book.layout.font_size_pt * 1.25;
        book.paper_caliper_mm = 0.08 + 0.02 * f64::from(n);
        book.imposition.sheets_per_signature = n as usize + 1;
        book.layout.added_pages.push(AddedPage {
            id: format!("credits-{n}"),
            kind: AddedPageKind::Credits,
            position: AddedPagePosition::AfterTitle,
            starts_on: AddedPageStart::NextPage,
            name: format!("Credits {n}"),
            heading: None,
            text: Some(format!("Printed for book {n}")),
            source: None,
            asset_id: None,
            framing: Default::default(),
            list_in_contents: false,
            enabled: true,
        });
    }
    let mut session = QuireSession::new();
    session
        .load_project_archive(&export_project_archive(&project).unwrap())
        .unwrap();
    session
}

#[test]
fn split_validation_identifies_the_untitled_draft_book_before_and_during_apply() {
    let mut session = bindings(&[4]);
    let version = session.state_version();
    let before = session.project().unwrap().volumes.clone();
    for index in 0..3 {
        let mut draft = partition(&[1, 3, 4]);
        draft[index].title = "   ".into();
        for error in [
            session
                .preview_physical_splits(draft.clone(), None)
                .unwrap_err(),
            session.set_physical_splits(draft).unwrap_err(),
        ] {
            let error = error.to_structured();
            assert_eq!(error.code, ErrorCode::InvalidInput);
            assert_eq!(error.volume_id, Some(index as u32 + 1));
            assert_eq!(error.reason, Some(ErrorReason::MissingBookTitle));
        }
        assert_eq!(session.state_version(), version);
        assert_eq!(session.project().unwrap().volumes, before);
    }
}

#[test]
fn split_validation_reports_auto_titles_and_keeps_manual_edits_available() {
    let mut work = MarkdownImporter.import(b"# Story\n\nText.").unwrap();
    work.metadata.title.clear();
    let mut session = crate::common::make_session(work, false).unwrap();
    let version = session.state_version();
    for error in [
        session
            .preview_auto_splits(None, 200, None, None, false)
            .unwrap_err(),
        session
            .auto_split_volumes(None, 200, None, None, false)
            .unwrap_err(),
    ] {
        let detail = error.to_structured();
        assert_eq!(detail.reason, Some(ErrorReason::MissingBookTitle));
        assert_eq!(detail.volume_id, Some(1));
    }
    assert_eq!(session.state_version(), version);
    session
        .preview_auto_splits(None, 200, Some("Title"), None, false)
        .unwrap();
    session.set_physical_splits(partition(&[1])).unwrap();
}

#[test]
fn a_move_survives_an_unrelated_split_merge_or_replacement_even_when_renumbered() {
    for (initial_pattern, next_pattern) in [
        (None, None),
        (None, Some("Book {n}")),
        (Some("Book {n}"), Some("Book {n}")),
        (Some("Book {n} of {total}"), Some("Book {n} of {total}")),
    ] {
        let named = |ends: &[u32]| {
            let mut books = partition(ends);
            if initial_pattern.is_none() {
                for (i, book) in books.iter_mut().enumerate() {
                    book.title = format!("Book {}", i + 1);
                }
            }
            books
        };
        for (prior, next) in [
            (&[1, 6, 8][..], &[3, 6, 7, 8][..]),
            (&[1, 6, 7, 8], &[3, 6, 8]),
            (&[1, 6, 7], &[3, 6, 8]),
        ] {
            let mut session = custom_bindings(8, named(prior), initial_pattern);
            let original = session.project().unwrap().volumes.clone();
            let mut specs = named(next);
            if prior.last() == Some(&7) {
                specs[2].node_ids = vec![NodeId(8)];
            }
            let draft = session
                .preview_physical_splits(specs.clone(), next_pattern)
                .unwrap();
            session
                .set_physical_splits_with_options(specs, next_pattern, Some(draft.state_version))
                .unwrap();
            let after = session.project().unwrap().volumes.clone();
            for i in 0..2 {
                assert_eq!(draft.volumes[i].author_line, original[i].author_line);
                check_settings(&after[i], &original[i]);
            }
            session.undo().unwrap();
            assert_eq!(session.project().unwrap().volumes, original);
            session.redo().unwrap();
            assert_eq!(session.project().unwrap().volumes, after);
        }
    }
}

#[test]
fn a_move_between_identically_named_books_survives_a_split_at_either_end() {
    for (prior, next, donors) in [
        ([1, 6, 8], [3, 6, 7, 8], [0, 1, 2, 2]),
        ([2, 3, 8], [1, 2, 5, 8], [0, 0, 1, 2]),
    ] {
        let mut session = bindings(&prior);
        let original = session.project().unwrap().volumes.clone();
        session.set_physical_splits(partition(&next)).unwrap();
        for (book, donor) in session.project().unwrap().volumes.iter().zip(donors) {
            check_settings(book, &original[donor]);
        }
    }
}

#[test]
fn splitting_a_book_while_moving_its_edge_preserves_distinct_surviving_labels() {
    let pattern = Some("Book {n}");
    let mut session = custom_bindings(6, partition(&[1, 6]), pattern);
    let original = session.project().unwrap().volumes.clone();
    session
        .set_physical_splits_with_options(partition(&[3, 5, 6]), pattern, None)
        .unwrap();
    for (book, donor) in session.project().unwrap().volumes.iter().zip([0, 1, 1]) {
        check_settings(book, &original[donor]);
    }
    session.undo().unwrap();

    // A merged book can keep the earlier name. Without two distinct surviving
    // books, the largest overlap still determines its settings.
    session
        .set_physical_splits_with_options(partition(&[6]), pattern, None)
        .unwrap();
    check_settings(&session.project().unwrap().volumes[0], &original[1]);
    session.undo().unwrap();

    let mut duplicates = partition(&[3, 5, 6]);
    duplicates[2].subtitle = original[1].subtitle.clone();
    session
        .set_physical_splits_with_options(duplicates, pattern, None)
        .unwrap();
    for book in &session.project().unwrap().volumes {
        check_settings(book, &original[1]);
    }
}

fn check_settings(after: &PhysicalBook, original: &PhysicalBook) {
    assert_eq!(after.layout, original.layout);
    assert_eq!(after.author_line, original.author_line);
    assert_eq!(after.toc, original.toc);
    assert_eq!(after.imposition, original.imposition);
    assert_eq!(after.paper_caliper_mm, original.paper_caliper_mm);
}

fn toc_edits(mut fields: Value) -> (TypographyPatch, Vec<PhysicalSplitSpec>) {
    let typography = from_value(fields.clone()).unwrap();
    let mut splits = partition(&[1, 4]);
    fields["title"] = json!("Revised book");
    fields["node_ids"] = json!(splits[1].node_ids);
    splits[1] = from_value(fields).unwrap();
    (typography, splits)
}

#[test]
fn partial_toc_edits_preserve_the_books_other_settings_in_both_commands() {
    let mut session = bindings(&[2, 4]);
    let original = session
        .set_typography(
            2,
            from_value(json!({"toc": {"enabled": true, "depth": 3}})).unwrap(),
        )
        .unwrap();
    for (mut fields, enabled) in [
        (json!({}), true),
        (json!({"include_toc": false}), false),
        (json!({"include_toc": true}), true),
        (json!({"toc": {"enabled": false}}), false),
        (json!({"toc": {"enabled": true}}), true),
        (
            json!({"include_toc": false, "toc": {"enabled": false}}),
            false,
        ),
        (json!({"include_toc": true, "toc": {"enabled": true}}), true),
    ] {
        fields["toc"]["style"] = json!("compact");
        let (patch, splits) = toc_edits(fields);
        let expected = TocConfig {
            enabled,
            style: TocStyle::Compact,
            ..original.toc.clone()
        };
        let preview = session
            .preview_physical_splits(splits.clone(), None)
            .unwrap();
        let applied = session.set_physical_splits(splits).unwrap();
        assert_eq!(
            preview.volumes[1].estimated_pages,
            applied[1].estimated_pages
        );
        assert_eq!(session.project().unwrap().volumes[1].toc, expected);
        session.undo().unwrap();

        let preview = session
            .preview_typography_impact(2, patch.clone(), None)
            .unwrap();
        let applied = session.set_typography(2, patch).unwrap();
        assert_eq!(preview.book_pages, applied.book_pages);
        assert_eq!(applied.toc, expected);
        session.undo().unwrap();
    }
}

#[test]
fn conflicting_toc_flags_leave_both_books_and_history_intact() {
    let mut session = bindings(&[2, 4]);
    session.set_physical_splits(partition(&[1, 4])).unwrap();
    session.undo().unwrap();
    let original = session.project().unwrap().volumes.clone();
    let version = session.state_version();
    let depths = (session.undo_depth(), session.redo_depth());
    for flag in [false, true] {
        let (patch, splits) = toc_edits(json!({
            "include_toc": flag, "toc": {"enabled": !flag, "title": "New contents"}
        }));
        for error in [
            session
                .preview_physical_splits(splits.clone(), None)
                .unwrap_err(),
            session.set_physical_splits(splits).unwrap_err(),
            session
                .preview_typography_impact(2, patch.clone(), None)
                .unwrap_err(),
            session.set_typography(2, patch).unwrap_err(),
        ] {
            assert_eq!(error.code(), ErrorCode::InvalidInput);
            assert!(error.to_string().contains("include_toc"));
            assert!(error.to_string().contains("toc.enabled"));
        }
        assert_eq!(session.project().unwrap().volumes, original);
        assert_eq!(session.state_version(), version);
        assert_eq!((session.undo_depth(), session.redo_depth()), depths);
    }
}

#[test]
fn moving_either_edge_preserves_every_surviving_books_settings_and_inserts() {
    for initial in [&[1, 7][..], &[6, 7], &[2, 3, 9], &[4, 8, 9]] {
        let mut session = bindings(initial);
        let original = session.project().unwrap().volumes.clone();
        for edge in 0..initial.len() - 1 {
            let lower = if edge == 0 { 0 } else { initial[edge - 1] };
            for end in lower + 1..initial[edge + 1] {
                if end == initial[edge] {
                    continue;
                }
                let mut next = initial.to_vec();
                next[edge] = end;
                let specs = partition(&next);
                let draft = session
                    .preview_physical_splits(specs.clone(), None)
                    .unwrap();
                assert_eq!(session.project().unwrap().volumes, original);
                let applied = session
                    .set_physical_splits_with_options(
                        specs.clone(),
                        None,
                        Some(draft.state_version),
                    )
                    .unwrap();
                for (i, book) in session.project().unwrap().volumes.iter().enumerate() {
                    check_settings(book, &original[i]);
                    assert_eq!(book.node_ids, specs[i].node_ids);
                    assert_eq!(draft.volumes[i].author_line, original[i].author_line);
                    assert_eq!(
                        draft.volumes[i].estimated_signature_plan,
                        applied[i].estimated_signature_plan
                    );
                    assert_eq!(
                        draft.volumes[i].estimated_spine_mm,
                        applied[i].estimated_spine_mm
                    );
                }
                session.undo().unwrap();
                assert_eq!(session.project().unwrap().volumes, original);
            }
        }
    }
}

#[test]
fn a_boundary_move_uses_expanded_chapters_and_survives_an_archive_round_trip() {
    let mut session = bindings(&[1, 7]);
    let group = session
        .group_literary(
            NodeKind::Part,
            "Prologue".into(),
            &[NodeId(1), NodeId(2), NodeId(3)],
        )
        .unwrap();
    let original = session.project().unwrap().volumes.clone();
    let mut specs = partition(&[3, 7]);
    specs[0].node_ids = vec![group];
    specs[0].title = "Beginnings".into();
    specs[1].include_toc = Some(true);
    session.set_physical_splits(specs).unwrap();
    let bytes = session.export_project_archive().unwrap();
    session.load_project_archive(&bytes).unwrap();
    let books = &session.project().unwrap().volumes;
    check_settings(&books[0], &original[0]);
    assert_eq!(books[0].title, "Beginnings");
    assert!(books[1].toc.enabled);
    assert_eq!(books[1].layout, original[1].layout);
}

#[test]
fn splitting_a_surviving_book_after_removing_another_inherits_only_from_the_survivor() {
    let mut session = bindings(&[2, 8]);
    let original = session.project().unwrap().volumes.clone();
    // Same count, but Book 1 disappears and both new books are portions of Book 2.
    let mut replacement = partition(&[4, 8]);
    replacement[0].node_ids = vec![NodeId(3), NodeId(4)];
    session.set_physical_splits(replacement).unwrap();
    for book in &session.project().unwrap().volumes {
        check_settings(book, &original[1]);
    }
    session.undo().unwrap();
    session.set_physical_splits(partition(&[2, 5, 8])).unwrap();
    for (book, donor) in session.project().unwrap().volumes.iter().zip([0, 1, 1]) {
        check_settings(book, &original[donor]);
    }
}

fn with_print_selections(ends: &[u32]) -> QuireSession {
    let mut session = bindings(ends);
    for index in 0..ends.len() {
        session
            .set_imposition(
                index as u32 + 1,
                quire_core::session::ImpositionPatch {
                    page_range: Some(Some(format!("{0}-{0}", index + 1))),
                    custom_signatures: Some(Some(vec![index + 1, 2])),
                    sheet_width_mm: Some(305.25),
                    front_flyleaves: Some(1),
                    back_offset_x_mm: Some(-0.75),
                    print_offset_y_mm: Some(1.25),
                    printer_checked: Some(true),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    session
}

fn reported_resets(warnings: &[quire_core::diagnostics::StructuredWarning]) -> Vec<u32> {
    warnings
        .iter()
        .filter_map(|warning| {
            if let Some(quire_core::diagnostics::WarningDetail::BookPrintSelectionReset {
                volume_id,
                page_range,
                custom_signatures,
            }) = warning.detail
            {
                assert!(page_range && custom_signatures && !warning.is_informational());
                return Some(volume_id);
            }
            None
        })
        .collect()
}

fn check_selection_history(session: &mut QuireSession, before: &[PhysicalBook]) {
    let after = session.project().unwrap().volumes.clone();
    session.undo().unwrap();
    assert_eq!(session.project().unwrap().volumes, before);
    session.redo().unwrap();
    assert_eq!(session.project().unwrap().volumes, after);
    let bytes = session.export_project_archive().unwrap();
    let mut reopened = QuireSession::new();
    let report = reopened.load_project_archive(&bytes).unwrap();
    assert_eq!(reopened.project().unwrap().volumes, after);
    assert!(reported_resets(&report.structured_warnings).is_empty());
}

#[test]
fn only_the_same_ordered_chapters_retain_page_ranges_and_explicit_schedules() {
    for (ends, lost) in [
        (vec![2, 4, 8], vec![]),
        (vec![2, 3, 4, 8], vec![2]),
        (vec![2, 6, 8], vec![2, 3]),
        (vec![4, 8], vec![1, 2]),
        (vec![8], vec![1, 2, 3]),
    ] {
        let mut session = with_print_selections(&[2, 4, 8]);
        let before = session.project().unwrap().volumes.clone();
        let mut draft = partition(&ends);
        for spec in &mut draft {
            spec.title = "A new title".into();
        }
        let preview = session
            .preview_physical_splits(draft.clone(), None)
            .unwrap();
        assert_eq!(session.project().unwrap().volumes, before);
        let applied = session
            .set_physical_splits_with_options(draft, None, Some(preview.state_version))
            .unwrap();
        for result in [&preview.volumes, &applied] {
            assert_eq!(reported_resets(&result[0].structured_warnings), lost);
            for book in &result[1..] {
                assert!(reported_resets(&book.structured_warnings).is_empty());
            }
        }
        for book in &session.project().unwrap().volumes {
            if let Some(old) = before.iter().find(|v| v.node_ids == book.node_ids) {
                assert_eq!(book.imposition, old.imposition);
            } else {
                assert!(book.imposition.page_range.is_none());
                assert!(book.imposition.custom_signatures.is_none());
                assert_eq!(book.imposition.sheet_width_mm, 305.25);
                assert_eq!(book.imposition.front_flyleaves, 1);
                assert_eq!(book.imposition.back_offset_x_mm, -0.75);
                assert_eq!(book.imposition.print_offset_y_mm, 1.25);
                assert!(book.imposition.printer_checked);
            }
        }
        check_selection_history(&mut session, &before);
    }
}

#[test]
fn an_automatic_split_does_not_repeat_the_first_books_print_selection() {
    let mut session = with_print_selections(&[50]);
    let before = session.project().unwrap().volumes.clone();
    let preview = session
        .preview_auto_splits(None, 24, None, None, false)
        .unwrap();
    let applied = session
        .auto_split_volumes(None, 24, None, None, false)
        .unwrap();
    assert!(applied.len() > 1);
    for result in [&preview.volumes, &applied] {
        assert_eq!(reported_resets(&result[0].structured_warnings), [1]);
    }
    for book in &session.project().unwrap().volumes {
        assert!(book.imposition.page_range.is_none());
        assert!(book.imposition.custom_signatures.is_none());
    }
    check_selection_history(&mut session, &before);
}

#[test]
fn append_resets_the_receiving_book_and_keeps_unrelated_books_printable() {
    use quire_core::importer::{AppendOptions, ImporterRegistry};
    let registry = ImporterRegistry::new().with_builtin_text_importers();
    for (target, create, receiver) in [(Some(1), false, 1), (None, false, 2), (None, true, 3)] {
        let mut session = with_print_selections(&[3, 6]);
        let before = session.project().unwrap().volumes.clone();
        let report = session
            .append_manuscript_with_registry(
                &registry,
                Some("extra.md"),
                b"# Extra\n\nNew chapter.".to_vec(),
                AppendOptions {
                    target_volume_id: target,
                    new_volume_title: create.then(|| "New book".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(reported_resets(&report.structured_warnings), [receiver]);
        let project = session.project().unwrap();
        for book in &project.volumes {
            let mut expected = before[(book.id as usize).min(before.len()) - 1]
                .imposition
                .clone();
            if book.id == receiver {
                expected.page_range = None;
                expected.custom_signatures = None;
            }
            assert_eq!(book.imposition, expected);
        }
        check_selection_history(&mut session, &before);
    }
}

fn insert_changes(volumes: &[quire_core::structure::VolumeEstimate]) -> Option<(usize, usize)> {
    use quire_core::diagnostics::WarningDetail;
    let mut result = None;
    for (index, volume) in volumes.iter().enumerate() {
        for warning in &volume.structured_warnings {
            if let Some(WarningDetail::SplitAddedPagesChanged { removed, added }) = warning.detail {
                assert_eq!(index, 0);
                assert!(!warning.is_informational());
                assert!(volume.warnings.contains(&warning.message));
                assert!(result.replace((removed, added)).is_none());
            }
        }
    }
    result
}

fn check_insert_changes(
    session: &mut QuireSession,
    ends: &[u32],
    expected: Option<(usize, usize)>,
) {
    let draft = session
        .preview_physical_splits(partition(ends), None)
        .unwrap();
    assert_eq!(insert_changes(&draft.volumes), expected);
    let applied = session
        .set_physical_splits_with_options(partition(ends), None, Some(draft.state_version))
        .unwrap();
    assert_eq!(insert_changes(&applied), expected);
}

#[test]
fn only_changes_in_printed_insert_copies_warn_across_explicit_and_automatic_splits() {
    let mut session = bindings(&[1, 36]);
    check_insert_changes(&mut session, &[17, 36], None);
    check_insert_changes(&mut session, &[17, 36], None);
    check_insert_changes(&mut session, &[8, 17, 24, 36], Some((0, 2)));
    check_insert_changes(&mut session, &[36], Some((3, 0)));

    for target in [24, 240] {
        let before = session.project().unwrap().volumes.len();
        let preview = session
            .preview_auto_splits(None, target, None, None, false)
            .unwrap();
        let after = preview.volumes.len();
        assert_ne!(before, after);
        let expected = Some((before.saturating_sub(after), after.saturating_sub(before)));
        assert_eq!(insert_changes(&preview.volumes), expected);
        let applied = session
            .auto_split_volumes(None, target, None, None, false)
            .unwrap();
        assert_eq!(insert_changes(&applied), expected);
    }
}

fn set_inserts(session: &mut QuireSession, book: u32, pages: Vec<AddedPage>) {
    session
        .set_typography(
            book,
            TypographyPatch {
                added_pages: Some(pages),
                ..Default::default()
            },
        )
        .unwrap();
}

#[test]
fn moving_a_divider_can_drop_or_reactivate_an_insert_without_dropping_its_settings() {
    for end in [2, 3] {
        let mut session = bindings(&[1, 6]);
        let node_id = session
            .group_literary(NodeKind::Part, "Part".into(), &[NodeId(2), NodeId(3)])
            .unwrap();
        let mut page = session.project().unwrap().volumes[1].layout.added_pages[0].clone();
        page.position = AddedPagePosition::AfterDivider { node_id };
        let mut disabled = page.clone();
        disabled.id = "unused".into();
        disabled.enabled = false;
        set_inserts(&mut session, 2, vec![page, disabled]);
        check_insert_changes(&mut session, &[end, 6], Some((1, 0)));
        check_insert_changes(&mut session, &[end, 6], None);
        check_insert_changes(&mut session, &[1, 6], Some((0, 1)));
    }
}

#[test]
fn a_reactivated_copy_is_compared_to_the_revision_that_printed_before_the_move() {
    use quire_core::model::AssetId;
    for (artwork, revised, expected) in [
        (false, false, None),
        (false, true, Some((1, 1))),
        (true, true, None),
    ] {
        let mut session = bindings(&[6]);
        let node_id = session
            .group_literary(NodeKind::Part, "Part".into(), &[NodeId(2), NodeId(3)])
            .unwrap();
        let mut page = session.project().unwrap().volumes[0].layout.added_pages[0].clone();
        page.position = AddedPagePosition::AfterDivider { node_id };
        if artwork {
            let art = br#"<svg xmlns="http://www.w3.org/2000/svg" width="300" height="50"><rect width="300" height="50"/></svg>"#;
            assert!(session.ensure_custom_asset("plate", "image/svg+xml", art.to_vec()));
            page.asset_id = Some(AssetId("plate".into()));
        }
        set_inserts(&mut session, 1, vec![page.clone()]);
        check_insert_changes(&mut session, &[1, 6], None);
        page.name = "Revised label".into();
        if revised {
            page.text = Some("New credits".into());
        }
        set_inserts(&mut session, 2, vec![page]);
        check_insert_changes(&mut session, &[2, 6], expected);
        session.undo().unwrap();
        set_inserts(&mut session, 2, vec![]);
        check_insert_changes(&mut session, &[2, 6], Some((0, 1)));
    }
}
