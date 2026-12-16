use crate::common;
use quire_core::archive::export_project_archive;
use quire_core::error::ErrorCode;
use quire_core::importer::{Importer, MarkdownImporter};
use quire_core::model::{NodeId, NodeKind, Project, Work};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::structure::group_literary_nodes;
use serde_json::{Value, from_value, json};

fn manuscript() -> Work {
    let text = (1..=4)
        .map(|n| format!("# Story {n}\n\nFirst.\n\nSecond.\n\nThird.\n\n"))
        .collect::<String>();
    let mut work = MarkdownImporter.import(text.as_bytes()).unwrap();
    work.assets
        .insert("cap", "image/png", common::make_png(8, 8));
    work
}

fn reject_foreign(session: &mut QuireSession, volume: u32, fields: Value) {
    let patch: TypographyPatch = from_value(fields).unwrap();
    let before = session.project().unwrap().volumes.clone();
    let version = session.state_version();
    let depths = (session.undo_depth(), session.redo_depth());
    for error in [
        session
            .preview_typography_impact(volume, patch.clone(), None)
            .unwrap_err(),
        session.set_typography(volume, patch).unwrap_err(),
    ] {
        assert_eq!(error.code(), ErrorCode::InvalidInput);
        assert!(
            error
                .to_string()
                .contains(&format!("volume {}", 3 - volume))
        );
    }
    assert_eq!(session.project().unwrap().volumes, before);
    assert_eq!(session.state_version(), version);
    assert_eq!((session.undo_depth(), session.redo_depth()), depths);
}

#[test]
fn overrides_follow_the_printing_book_even_when_an_archive_assigns_a_whole_part() {
    let mut work = manuscript();
    let part = group_literary_nodes(
        &mut work,
        NodeKind::Part,
        "Part".into(),
        &[NodeId(3), NodeId(4)],
    )
    .unwrap();
    let mut project = Project::from_work(work);
    project.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];
    let mut second = project.volumes[0].clone();
    second.id = 2;
    second.node_ids = vec![part];
    project.volumes.push(second);
    let mut session = QuireSession::new();
    session
        .load_project_archive(&export_project_archive(&project).unwrap())
        .unwrap();

    for (node, owner) in [("1", 1), ("2", 1), ("3", 2), ("4", 2)] {
        for fields in [
            json!({"chapter_overrides": {(node): {"leading_delta_pt": 1.0}}}),
            json!({"chapter_overrides": {(node): {"tracking_em": 0.05}}}),
            json!({"chapter_overrides": {(node): {"drop_cap_asset": "cap"}}}),
            json!({"keep_with_next_blocks": {(node): [0]}}),
        ] {
            reject_foreign(&mut session, 3 - owner, fields.clone());
            let patch: TypographyPatch = from_value(fields).unwrap();
            session
                .preview_typography_impact(owner, patch.clone(), None)
                .unwrap();
            session.set_typography(owner, patch).unwrap();
            session.undo().unwrap();
        }
    }
}

#[test]
fn a_dormant_override_can_be_retained_or_cleared_but_cannot_grow_in_another_book() {
    let mut session = common::make_session(manuscript(), false).unwrap();
    let initial = json!({
        "chapter_overrides": {"3": {"leading_delta_pt": 1.0, "tracking_em": 0.03, "drop_cap_asset": "cap"}},
        "keep_with_next_blocks": {"3": [0, 1]}
    });
    session
        .set_typography(1, from_value(initial.clone()).unwrap())
        .unwrap();
    session
        .set_physical_splits(
            from_value(json!([
                {"title": "First", "node_ids": [1, 2]},
                {"title": "Second", "node_ids": [3, 4]}
            ]))
            .unwrap(),
        )
        .unwrap();
    let archive = session.export_project_archive().unwrap();
    session.load_project_archive(&archive).unwrap();
    let original = session.project().unwrap().volumes.clone();
    let version = session.state_version();
    session
        .set_typography(1, from_value(initial).unwrap())
        .unwrap();
    assert_eq!(session.state_version(), version);

    for edit in [
        json!({"chapter_overrides": {"3": {"leading_delta_pt": 2.0}}}),
        json!({"keep_with_next_blocks": {"3": [0, 2]}}),
        json!({"clear_chapter_overrides": true, "chapter_overrides": {"1": {"tracking_em": 0.1}}, "keep_with_next_blocks": {"3": [2]}}),
    ] {
        reject_foreign(&mut session, 1, edit);
    }

    let cleared = session
        .set_typography(
            1,
            from_value(json!({
                "chapter_overrides": {"3": {"drop_cap_asset": null, "tracking_em": 0}},
                "keep_with_next_blocks": {"3": [1]}
            }))
            .unwrap(),
        )
        .unwrap();
    let kept = &cleared.layout.chapter_overrides[&NodeId(3)];
    assert_eq!(kept.leading_delta_pt, 1.0);
    assert_eq!(kept.tracking_em, 0.0);
    assert!(kept.drop_cap_asset.is_none());
    assert_eq!(cleared.layout.keep_with_next_blocks[&NodeId(3)].len(), 1);
    session.undo().unwrap();
    for edit in [
        json!({"chapter_overrides": {"3": null}, "keep_with_next_blocks": {"3": null}}),
        json!({"clear_chapter_overrides": true, "keep_with_next_blocks": {"3": []}}),
    ] {
        let cleared = session
            .set_typography(1, from_value(edit).unwrap())
            .unwrap();
        assert!(cleared.layout.chapter_overrides.is_empty());
        assert!(cleared.layout.keep_with_next_blocks.is_empty());
        assert_eq!(session.project().unwrap().volumes[1], original[1]);
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, original);
    }
}
