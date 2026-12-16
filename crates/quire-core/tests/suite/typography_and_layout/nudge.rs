use quire_core::diagnostics::{BookDiagnostics, WarningCode};
use quire_core::model::{Block, ChapterStart, Inline, LiteraryNode, NodeId, NodeKind, Work};
use quire_core::session::{ChapterOverridePatch, NudgeReport, QuireSession, TypographyPatch};
use quire_core::typeset::MemoryProfile;

use crate::common;

/// Vary the number of one-line paragraphs across a page boundary. The same book then has
/// endings that can be pulled back, endings that cannot, and chapters with no short end.
fn book(rows: impl Iterator<Item = usize>, leading: f64, with_initial: bool) -> QuireSession {
    let mut work = Work::default();
    let initial = work
        .assets
        .insert("A.png", "image/png", common::make_png(96, 96));
    let mut patch = TypographyPatch {
        font_size_pt: Some(10.0),
        leading_pt: Some(13.5),
        chapter_start: Some(ChapterStart::NextPage),
        running_headers: Some(false),
        include_title_page: Some(false),
        ..Default::default()
    };
    for (index, count) in rows.enumerate() {
        let id = NodeId(index as u32 + 1);
        work.tree.push(LiteraryNode {
            id,
            kind: NodeKind::Chapter,
            title: format!("Section {count}"),
            blocks: (0..count)
                .map(|i| Block::paragraph(vec![Inline::Text(format!("A short row {i}."))]))
                .collect(),
            children: vec![],
        });
        patch.chapter_overrides.insert(
            id,
            Some(ChapterOverridePatch {
                leading_delta_pt: Some(leading),
                tracking_em: Some(0.02),
                drop_cap_asset: with_initial.then(|| Some(initial.clone())),
            }),
        );
    }
    let mut session = common::make_session(work, true).unwrap();
    session.set_typography(1, patch).unwrap();
    session
}

fn verify_report(report: &NudgeReport, before: &BookDiagnostics, after: &BookDiagnostics) {
    assert_eq!(report.before_pages, before.total_pages);
    assert_eq!(report.before_sheets, before.signature_plan.total_sheets);
    assert_eq!(
        report.before_short_trailing,
        before.short_trailing_pages.len()
    );
    assert_eq!(report.after_pages, after.total_pages);
    assert_eq!(
        report.after_short_trailing,
        after.short_trailing_pages.len()
    );
    assert_eq!(report.after_sheets, after.signature_plan.total_sheets);
    assert!(report.after_pages <= report.before_pages);
    assert!(report.after_sheets <= report.before_sheets);
    for action in report.actions.iter().filter(|a| a.resolved) {
        let span = |diag: &BookDiagnostics| {
            diag.chapters
                .iter()
                .find(|c| c.node_id == action.node_id)
                .unwrap()
                .page_span
        };
        assert!(span(after) < span(before));
        assert!(
            after
                .short_trailing_pages
                .iter()
                .all(|tail| tail.node_id != action.node_id)
        );
    }
}

#[test]
fn mixed_results_commit_only_verified_reductions_on_top_of_saved_overrides() {
    let mut reference = None;
    for (profile, check) in [
        (MemoryProfile::Balanced, false),
        (MemoryProfile::Balanced, true),
        (MemoryProfile::LowMemory, true),
    ] {
        let mut session = book(27..=41, -1.0, true);
        session.set_memory_profile(profile);
        let before = session.compile_and_inspect(1).unwrap();
        let saved = session.get_volume_settings(1).unwrap().layout;
        let version = session.state_version();
        let preview = check.then(|| session.nudge_trailing_pages(1, 0.5, 0.0, true).unwrap());
        assert_eq!(session.state_version(), version);
        assert_eq!(session.get_volume_settings(1).unwrap().layout, saved);
        let applied = session
            .nudge_trailing_pages_with_version(
                1,
                0.5,
                0.0,
                false,
                preview.as_ref().map(|r| r.state_version),
            )
            .unwrap();
        let after = session.compile_and_inspect(1).unwrap();
        verify_report(&applied, &before, &after);
        assert!(applied.actions.iter().any(|a| a.resolved), "{applied:?}");
        assert!(applied.actions.iter().any(|a| !a.resolved), "{applied:?}");
        if let Some(checked) = preview {
            verify_report(&checked, &before, &after);
            assert_eq!(
                serde_json::to_value(checked.actions).unwrap(),
                serde_json::to_value(&applied.actions).unwrap()
            );
        }
        let mut expected = saved.clone();
        for action in &applied.actions {
            assert!((-1.5..-1.0).contains(&action.leading_delta_pt));
            assert_eq!(action.tracking_em, 0.02);
            if action.resolved {
                expected
                    .chapter_overrides
                    .get_mut(&action.node_id)
                    .unwrap()
                    .leading_delta_pt = action.leading_delta_pt;
            }
        }
        assert_eq!(session.get_volume_settings(1).unwrap().layout, expected);
        assert_eq!(&expected, reference.get_or_insert_with(|| expected.clone()));
        session.undo().unwrap();
        assert_eq!(session.get_volume_settings(1).unwrap().layout, saved);
        session.redo().unwrap();
        assert_eq!(session.get_volume_settings(1).unwrap().layout, expected);
        verify_report(&applied, &before, &session.compile_and_inspect(1).unwrap());
    }
}

#[test]
fn disabled_or_saturated_leading_is_preserved_and_longer_tails_are_never_resolved() {
    // The usual four-decimal rounding would exceed this budget.
    let tracking_limit = 0.00509;
    for (leading, budget) in [(-1.0, 0.0), (-4.0, 0.5)] {
        let mut session = book(26..=49, leading, true);
        let saved = session.get_volume_settings(1).unwrap().layout;
        let before = session.compile_and_inspect(1).unwrap();
        let version = session.state_version();
        let depth = session.undo_depth();
        let checked = session
            .nudge_trailing_pages(1, budget, tracking_limit, true)
            .unwrap();
        assert!(!checked.actions.is_empty());
        for action in &checked.actions {
            assert_eq!(action.leading_delta_pt, leading);
            assert!((0.02 - tracking_limit..0.02).contains(&action.tracking_em));
            assert!(!action.resolved);
        }
        let applied = session
            .nudge_trailing_pages(1, budget, tracking_limit, false)
            .unwrap();
        verify_report(&checked, &before, &before);
        verify_report(&applied, &before, &before);
        assert_eq!(session.get_volume_settings(1).unwrap().layout, saved);
        assert_eq!(
            (session.state_version(), session.undo_depth()),
            (version, depth)
        );
    }
}

#[test]
fn same_page_reflow_reports_only_the_subset_that_will_be_applied() {
    let mut partial = false;
    for (height, gap) in [(120.0, 60.0), (130.0, 70.0), (138.0, 80.0)] {
        let mut session = book(9..=44, -1.0, false);
        session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_start: Some(ChapterStart::SamePage),
                    chapter_break_space_mm: Some(gap),
                    trim_width_mm: Some(90.0),
                    trim_height_mm: Some(height),
                    ..Default::default()
                },
            )
            .unwrap();
        let before = session.compile_and_inspect(1).unwrap();
        let checked = session.nudge_trailing_pages(1, 1.2, 0.0, true).unwrap();
        let count = checked.actions.iter().filter(|a| a.resolved).count();
        partial |= count > 0 && count < checked.actions.len();
        let applied = session.nudge_trailing_pages(1, 1.2, 0.0, false).unwrap();
        // Drop the candidate PDF and measure the saved book independently.
        session.set_memory_profile(MemoryProfile::LowMemory);
        let after = session.compile_and_inspect(1).unwrap();
        verify_report(&checked, &before, &after);
        verify_report(&applied, &before, &after);
        let overrides = session
            .get_volume_settings(1)
            .unwrap()
            .layout
            .chapter_overrides;
        for action in checked.actions {
            let expected = if action.resolved {
                action.leading_delta_pt
            } else {
                -1.0
            };
            assert_eq!(overrides[&action.node_id].leading_delta_pt, expected);
        }
    }
    assert!(partial, "the fixtures must exercise a mixed result");
}

#[test]
fn a_checked_nudge_cannot_overwrite_a_later_manual_adjustment() {
    let mut session = book(27..=41, -1.0, false);
    let checked = session.nudge_trailing_pages(1, 0.5, 0.0, true).unwrap();
    let node = checked.actions.iter().find(|a| a.resolved).unwrap().node_id;
    let mut edit = TypographyPatch::default();
    edit.chapter_overrides.insert(
        node,
        Some(ChapterOverridePatch {
            tracking_em: Some(0.04),
            ..Default::default()
        }),
    );
    let manual = session.set_typography(1, edit).unwrap();
    let result =
        session.nudge_trailing_pages_with_version(1, 0.5, 0.0, false, Some(checked.state_version));
    assert!(matches!(
        result,
        Err(quire_core::error::SessionError::StalePreview { .. })
    ));
    assert_eq!(
        session.get_volume_settings(1).unwrap().layout,
        manual.layout
    );
    assert_eq!(session.state_version(), manual.state_version);
}

#[test]
fn a_page_saved_cannot_push_later_text_past_the_opposite_trim_edge() {
    // The second chapter moves from recto to verso. An unbreakable word can extend into
    // the wide outer margin on recto but spill past the narrow inner margin on verso.
    for (width, clips) in [(33, false), (37, true)] {
        let mut session = book([34, 1].into_iter(), -1.0, false);
        session.edit_block(NodeId(2), 0, "W".repeat(width)).unwrap();
        session
            .set_typography(
                1,
                TypographyPatch {
                    hyphenate: Some(false),
                    margin_inner_mm: Some(8.0),
                    margin_outer_mm: Some(30.0),
                    ..Default::default()
                },
            )
            .unwrap();
        let before = session.compile_and_inspect(1).unwrap();
        let outside_trim = |book: &BookDiagnostics| {
            book.structured_warnings
                .iter()
                .any(|w| w.code == WarningCode::TextOutsideTrim)
        };
        assert!(!outside_trim(&before));
        let checked = session.nudge_trailing_pages(1, 0.5, 0.01, true).unwrap();
        let applied = session.nudge_trailing_pages(1, 0.5, 0.01, false).unwrap();
        let after = session.compile_and_inspect(1).unwrap();
        verify_report(&checked, &before, &after);
        verify_report(&applied, &before, &after);
        assert!(!outside_trim(&after));
        let trial = &checked.actions[0];
        assert_eq!(trial.resolved, !clips);
        assert_eq!(after.total_pages, before.total_pages - usize::from(!clips));

        let mut manual = TypographyPatch::default();
        manual.chapter_overrides.insert(
            trial.node_id,
            Some(ChapterOverridePatch {
                leading_delta_pt: Some(trial.leading_delta_pt),
                tracking_em: Some(trial.tracking_em),
                ..Default::default()
            }),
        );
        session.set_typography(1, manual).unwrap();
        let candidate = session.compile_and_inspect(1).unwrap();
        assert_eq!(candidate.total_pages, before.total_pages - 1);
        assert_eq!(outside_trim(&candidate), clips);
    }
}
