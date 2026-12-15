use quire_core::importer::{AppendOptions, ImporterRegistry};
use quire_core::model::{NodeId, NodeKind, bounds::MAX_PAGE_SUBTITLE_CHARS};
use quire_core::session::{
    ApplyReplaceManuscriptArgs, QuireSession, SplitsMigrationStatus, TypographyPatch,
};

use super::{bindings, custom_bindings, partition};

/// The partition, its report and what the typesetter prints must agree, including on provenance.
fn check_lines(session: &QuireSession, expected: &[(Option<&str>, Option<&str>)]) {
    let report = session.inspect_structure(0, 40).unwrap();
    assert_eq!(report.volumes.len(), expected.len());
    for (estimate, &(text, pattern)) in report.volumes.iter().zip(expected) {
        let book = session
            .project()
            .unwrap()
            .volume(estimate.volume_id)
            .unwrap();
        assert_eq!(book.subtitle.as_deref(), text);
        assert_eq!(book.subtitle_pattern.as_deref(), pattern);
        assert_eq!(estimate.subtitle, book.subtitle);
        assert_eq!(estimate.subtitle_pattern, book.subtitle_pattern);
        let settings = session.get_volume_settings(book.id).unwrap();
        assert_eq!(settings.title_page_lines.unwrap().subtitle, book.subtitle);
    }
}

#[test]
fn append_updates_generated_numbers_after_reopen_and_keeps_matching_literal_text() {
    let registry = ImporterRegistry::new().with_builtin_text_importers();
    for pattern in [Some("Book {n}"), Some("Band {n}/{total}"), None] {
        let mut specs = partition(&[2, 4]);
        if pattern.is_none() {
            // Old archives have only the printed text. Its origin cannot be inferred.
            specs[0].subtitle = Some("Book 1".into());
        }
        let mut session = custom_bindings(4, specs, pattern);
        session
            .set_typography(
                2,
                TypographyPatch {
                    subtitle: Some(Some("Book 2".into())),
                    ..Default::default()
                },
            )
            .unwrap();
        let archive = session.export_project_archive().unwrap();
        session.load_project_archive(&archive).unwrap();
        let before = session.project().unwrap().volumes.clone();
        assert_eq!(before[1].subtitle_pattern, None);
        session
            .append_manuscript_with_registry(
                &registry,
                Some("append.md"),
                b"# Story 5\n\nFive.".to_vec(),
                AppendOptions {
                    new_volume_title: Some("Finale".into()),
                    ..Default::default()
                },
            )
            .unwrap();
        let (first, last) = match pattern {
            Some("Book {n}") => ("Book 1", Some("Book 3")),
            Some(_) => ("Band 1/3", Some("Band 3/3")),
            None => ("Book 1", None),
        };
        let expected = [
            (Some(first), pattern),
            (Some("Book 2"), None),
            (last, pattern),
        ];
        check_lines(&session, &expected);
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, before);
        session.redo().unwrap();
        check_lines(&session, &expected);
    }
}

#[test]
fn source_reset_retires_numbering_but_keeps_a_manual_first_line() {
    let registry = ImporterRegistry::new().with_builtin_text_importers();
    for manual in [None, Some("Book 1")] {
        let mut specs = partition(&[2, 4]);
        specs[0].subtitle = manual.map(str::to_owned);
        let mut session = custom_bindings(4, specs, Some("Book {n}"));
        let original = session.project().unwrap().volumes.clone();
        let stage = session
            .stage_replace_manuscript(
                &registry,
                Some("short.md"),
                b"# Story 4\n\nText of story 4.".to_vec(),
                Default::default(),
            )
            .unwrap();
        assert_eq!(
            stage.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );
        session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                source_digest: stage.source_digest,
                expected_state_version: stage.state_version,
            })
            .unwrap();
        check_lines(&session, &[(manual, None)]);
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, original);
        session.redo().unwrap();
        check_lines(&session, &[(manual, None)]);
    }
}

#[test]
fn volume_means_the_first_printed_group_across_loose_leaves_and_group_edits() {
    let mut session = bindings(&[5]);
    let spring = session
        .group_literary(NodeKind::Part, "Spring".into(), &[NodeId(2), NodeId(3)])
        .unwrap();
    session
        .group_literary(NodeKind::Part, "Autumn".into(), &[NodeId(4), NodeId(5)])
        .unwrap();
    let pattern = Some("{volume} {n}/{total}");
    for keep in [false, true] {
        let draft = session
            .preview_auto_splits(None, 300, None, pattern, keep)
            .unwrap();
        let explicit = session
            .preview_physical_splits(partition(&[5]), pattern)
            .unwrap();
        assert_eq!(draft.volumes[0].subtitle.as_deref(), Some("Spring 1/1"));
        assert_eq!(draft.volumes[0].subtitle, explicit.volumes[0].subtitle);
        session
            .auto_split_volumes(None, 300, None, pattern, keep)
            .unwrap();
        check_lines(&session, &[(Some("Spring 1/1"), pattern)]);
    }
    session
        .update_node(spring, Some("Winter".into()), None, None)
        .unwrap();
    check_lines(&session, &[(Some("Winter 1/1"), pattern)]);
    session
        .replace_text(None, "Winter", "Summer", true, false, true)
        .unwrap();
    check_lines(&session, &[(Some("Summer 1/1"), pattern)]);
    session
        .update_node(NodeId(2), None, None, Some(true))
        .unwrap();
    session
        .update_node(NodeId(3), None, None, Some(true))
        .unwrap();
    check_lines(&session, &[(Some("Autumn 1/1"), pattern)]);
    session.undo().unwrap();
    check_lines(&session, &[(Some("Summer 1/1"), pattern)]);
    session.ungroup_literary(spring).unwrap();
    check_lines(&session, &[(Some("Autumn 1/1"), pattern)]);
    session
        .group_literary(NodeKind::Part, "New".into(), &[NodeId(1)])
        .unwrap();
    check_lines(&session, &[(Some("New 1/1"), pattern)]);
}

#[test]
fn an_overlong_generated_line_refuses_the_edit_without_touching_history() {
    let mut session = custom_bindings(4, partition(&[2, 4]), Some("{volume} {n}/{total}"));
    let id = session
        .group_literary(NodeKind::Part, "A".into(), &[NodeId(1)])
        .unwrap();
    let long = "w".repeat(MAX_PAGE_SUBTITLE_CHARS);
    session
        .group_literary(NodeKind::Part, long.clone(), &[NodeId(2)])
        .unwrap();
    let structure = |session: &QuireSession| {
        serde_json::to_value(session.inspect_structure(0, 40).unwrap()).unwrap()
    };
    let original = structure(&session);
    let version = session.state_version();
    let depth = session.undo_depth();
    assert!(
        session
            .update_node(id, Some(long.clone()), None, None)
            .is_err()
    );
    assert!(
        session
            .replace_text(None, "A", &long, true, false, true)
            .is_err()
    );
    // Excluding the first group would expose the oversized name of the next one.
    for title in [None, Some("Renamed".to_owned())] {
        assert!(
            session
                .update_node(NodeId(1), title, None, Some(true))
                .is_err()
        );
        assert_eq!(structure(&session), original);
    }
    assert_eq!(session.state_version(), version);
    assert_eq!(session.undo_depth(), depth);
}
