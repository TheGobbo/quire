use super::*;
use crate::archive::export_project_archive;
use crate::diagnostics::WarningDetail;
use crate::importer::{Importer, ImporterRegistry, MarkdownImporter};
use crate::session::QuireSession;

fn selected_books() -> Project {
    let source = b"# First\n\nOpening.\n\n# Second\n\nMiddle.\n\n# Third\n\nEnding.";
    let mut project = Project::from_work(MarkdownImporter.import(source).unwrap());
    let first = &mut project.volumes[0];
    first.id = 4;
    first.imposition.back_offset_x_mm = 2.;
    first.imposition.printer_checked = true;
    first.imposition.page_range = Some("1".into());
    let mut second = first.clone();
    second.id = 9;
    second.node_ids = first.node_ids.split_off(2);
    second.imposition.page_range = None;
    second.imposition.custom_signatures = Some(vec![1, 2]);
    project.volumes.push(second);
    project
}

fn resets(warnings: &[StructuredWarning]) -> Vec<(u32, bool, bool)> {
    warnings
        .iter()
        .filter_map(|w| match w.detail {
            Some(WarningDetail::BookPrintSelectionReset {
                volume_id,
                page_range,
                custom_signatures,
            }) => Some((volume_id, page_range, custom_signatures)),
            _ => None,
        })
        .collect()
}

#[test]
fn replacement_compares_bound_material_in_order_and_only_resets_affected_books() {
    let project = selected_books();
    let mut incoming = project.work().unwrap().clone();
    incoming.metadata.title = "Another edition".into();
    for node in &mut incoming.tree {
        node.id.0 += 10;
    }
    let (same, report) = plan(&project, incoming.clone(), Default::default());
    assert_eq!(same.planned_volumes, project.volumes);
    assert!(resets(&report.structured_import_warnings).is_empty());

    // Matched chapter labels and stable IDs do not imply identical prose.
    for (index, expected) in [(0, (4, true, false)), (2, (9, false, true))] {
        let mut revised = incoming.clone();
        revised.tree[index].blocks = vec![para("Entirely new material.")];
        let (job, report) = plan(&project, revised, Default::default());
        assert_eq!(resets(&report.structured_import_warnings), [expected]);
        let mut books = project.volumes.clone();
        books[0].imposition.page_range = (index != 0).then(|| "1".into());
        books[1].imposition.custom_signatures = (index != 2).then(|| vec![1, 2]);
        assert_eq!(job.planned_volumes, books);
    }

    let mut one = Project::from_work(incoming.clone());
    one.volumes[0].imposition.page_range = Some("1-2".into());
    one.volumes[0].imposition.custom_signatures = Some(vec![2]);
    incoming.tree.swap(0, 1);
    let (_, reordered) = plan(&one, incoming, Default::default());
    assert_eq!(
        resets(&reordered.structured_import_warnings),
        [(1, true, true)]
    );
}

#[test]
fn only_the_book_opening_a_new_part_receives_its_divider() {
    let project = selected_books();
    let mut incoming = project.work().unwrap().clone();
    let children = std::mem::take(&mut incoming.tree);
    incoming.tree.push(LiteraryNode {
        id: NodeId(10),
        kind: NodeKind::Part,
        title: "New divider".into(),
        blocks: Vec::new(),
        children,
    });
    let (job, report) = plan(&project, incoming, Default::default());
    assert_eq!(
        resets(&report.structured_import_warnings),
        [(4, true, false)]
    );
    assert_eq!(job.planned_volumes[1], project.volumes[1]);
}

#[test]
fn an_excluded_part_introduction_is_distinct_from_its_printed_divider() {
    let mut work = Work::default();
    work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Part,
        title: "Part one".into(),
        blocks: vec![para("An introduction to our opening section.")],
        children: vec![leaf(2, "First", vec![para("Opening.")])],
    });
    for included in [false, true] {
        let mut project = Project::from_work(work.clone());
        if !included {
            project.volumes[0].node_ids = vec![NodeId(2)];
        }
        project.volumes[0].imposition.page_range = Some("1".into());
        let mut incoming = work.clone();
        incoming.tree[0].blocks = vec![para("An introduction to our opening section, revised.")];
        let (job, report) = plan(&project, incoming, Default::default());
        assert_eq!(job.planned_volumes[0].node_ids, project.volumes[0].node_ids);
        assert_eq!(
            !resets(&report.structured_import_warnings).is_empty(),
            included
        );
        assert_eq!(
            job.planned_volumes[0].imposition.page_range.is_none(),
            included
        );
    }
}

#[test]
fn source_changes_follow_the_image_that_will_print_even_inside_quotes() {
    let image_work = |path: &str, bytes: &[u8]| {
        let mut work = Work::default();
        work.assets.insert(path, "image/png", bytes.to_vec());
        let image = Block::Image {
            asset_id: AssetId(path.into()),
            alt: path.into(),
            caption: Some("Map".into()),
        };
        work.tree
            .push(leaf(1, "Opening", vec![Block::BlockQuote(vec![image])]));
        work
    };
    let mut project = Project::from_work(image_work("old.png", b"map"));
    project.volumes[0].imposition.page_range = Some("1".into());
    for (path, bytes, changed) in [("new.png", b"map", false), ("old.png", b"ink", true)] {
        let (job, report) = plan(&project, image_work(path, bytes), Default::default());
        assert_eq!(
            job.planned_volumes[0].imposition.page_range.is_none(),
            changed
        );
        assert_eq!(
            !resets(&report.structured_import_warnings).is_empty(),
            changed
        );
    }
}

#[test]
fn collapse_reports_discarded_selections_once_and_undo_restores_their_owners() {
    let project = selected_books();
    for (text, expected) in [
        (
            "# First\n\nOpening.\n\n# Second\n\nMiddle.",
            vec![(9, false, true)],
        ),
        (
            "# Third\n\nEnding.",
            vec![(4, true, false), (9, false, true)],
        ),
    ] {
        let mut session = QuireSession::new();
        session
            .load_project_archive(&export_project_archive(&project).unwrap())
            .unwrap();
        let stage = session
            .stage_replace_manuscript(
                &ImporterRegistry::new().with_builtin_text_importers(),
                Some("subset.md"),
                text.as_bytes().to_vec(),
                Default::default(),
            )
            .unwrap();
        assert_eq!(
            stage.splits_status,
            SplitsMigrationStatus::ResetToSingleVolume
        );
        assert_eq!(resets(&stage.structured_import_warnings), expected);
        assert_eq!(session.project().unwrap().volumes, project.volumes);
        let applied = session
            .apply_replace_manuscript(ApplyReplaceManuscriptArgs {
                stage_id: stage.stage_id,
                expected_state_version: stage.state_version,
                source_digest: stage.source_digest,
            })
            .unwrap();
        assert_eq!(resets(&applied.structured_warnings), expected);
        let after = session.project().unwrap().volumes.clone();
        assert_eq!(after.len(), 1);
        assert_eq!(after[0].id, 1);
        assert_eq!(
            after[0].imposition.page_range.is_some(),
            expected.len() == 1
        );
        assert!(after[0].imposition.custom_signatures.is_none());
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, project.volumes);
        session.redo().unwrap();
        assert_eq!(session.project().unwrap().volumes, after);
        let archive = session.export_project_archive().unwrap();
        let reopened = session.load_project_archive(&archive).unwrap();
        assert!(resets(&reopened.structured_import_warnings).is_empty());
        assert!(resets(&reopened.structured_warnings).is_empty());
        assert_eq!(session.project().unwrap().volumes, after);
    }
}
