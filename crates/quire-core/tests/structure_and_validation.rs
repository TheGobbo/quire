mod common;

use quire_core::archive::export_project_archive;
use quire_core::error::SessionError;
use quire_core::model::{
    AssetStore, Block, DropCapStyle, ImageSpecPatch, Inline, LiteraryNode, NodeId, NodeKind,
    Project, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, MAX_COMPILE_WORDS, QuireSession, TypographyPatch};
use quire_core::structure::PhysicalSplitSpec;

fn make_flat_work(chapter_count: u32, words_per_chapter: usize) -> Work {
    let body = "bindery ".repeat(words_per_chapter);
    let tree = (1..=chapter_count)
        .map(|i| LiteraryNode {
            id: NodeId(i),
            kind: NodeKind::Chapter,
            title: format!("Chapter {i}"),
            blocks: vec![Block::Paragraph(vec![Inline::Text(body.clone())])],
            children: Vec::new(),
        })
        .collect();
    Work {
        metadata: WorkMetadata {
            title: "Structured Saga".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree,
        assets: AssetStore::default(),
    }
}

#[test]
fn literary_grouping_nesting_ungroup_and_strict_rejection() {
    let mut session = common::make_session(make_flat_work(8, 200), false).unwrap();

    // Non-contiguous member IDs rejected cleanly.
    let err = session
        .group_literary(
            NodeKind::Volume,
            "Bad Group".into(),
            &[NodeId(1), NodeId(3)],
        )
        .expect_err("non-contiguous nodes must fail");
    assert!(err.to_string().contains("contiguous"));

    // Duplicate member IDs rejected cleanly.
    let err = session
        .group_literary(
            NodeKind::Volume,
            "Dup Group".into(),
            &[NodeId(1), NodeId(1)],
        )
        .expect_err("duplicate nodes must fail");
    assert!(err.to_string().contains("duplicate"));

    // Group chapters 1..=4 into Volume 1, then nest 1..=2 into Part A inside Volume 1.
    let vol1 = session
        .group_literary(
            NodeKind::Volume,
            "Volume 1: Clown".into(),
            &[NodeId(1), NodeId(2), NodeId(3), NodeId(4)],
        )
        .expect("group volume 1");
    let part_a = session
        .group_literary(NodeKind::Part, "Part A".into(), &[NodeId(1), NodeId(2)])
        .expect("nested group inside volume 1");

    let tree = &session.project().unwrap().work.tree;
    assert_eq!(tree[0].id, vol1);
    assert_eq!(tree[0].children[0].id, part_a);
    assert_eq!(tree[0].children[0].children.len(), 2);

    // Ungroup Part A restores Ch 1 and Ch 2 directly into Volume 1 in exact order.
    let restored = session.ungroup_literary(part_a).expect("ungroup part_a");
    assert_eq!(restored, 2);
    let vol1_children: Vec<NodeId> = session.project().unwrap().work.tree[0]
        .children
        .iter()
        .map(|n| n.id)
        .collect();
    assert_eq!(
        vol1_children,
        vec![NodeId(1), NodeId(2), NodeId(3), NodeId(4)]
    );
}

#[test]
fn physical_splits_expand_containers_preserve_settings_and_reject_overlaps() {
    let mut session = common::make_session(make_flat_work(12, 2500), false).unwrap();
    let v1 = session
        .group_literary(
            NodeKind::Volume,
            "Volume I".into(),
            &(1..=6).map(NodeId).collect::<Vec<_>>(),
        )
        .unwrap();
    let v2 = session
        .group_literary(
            NodeKind::Volume,
            "Volume II".into(),
            &(7..=12).map(NodeId).collect::<Vec<_>>(),
        )
        .unwrap();

    // Customize volume 1 typography before re-splitting to verify settings survive re-splits.
    session
        .set_typography(
            1,
            TypographyPatch {
                font_size_pt: Some(11.0),
                leading_pt: Some(14.5),
                ..Default::default()
            },
        )
        .unwrap();

    // Explicit split referencing container IDs expands them to leaf chapters automatically.
    let splits = session
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Book One".into(),
                subtitle: Some("Vol I".into()),
                author_line: None,
                node_ids: vec![v1],
                include_toc: Some(true),
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Book Two".into(),
                subtitle: Some("Vol II".into()),
                author_line: None,
                node_ids: vec![v2],
                include_toc: Some(false),
                toc: None,
            },
        ])
        .expect("explicit split by container ID");
    assert_eq!(splits.len(), 2);
    assert_eq!(splits[0].chapter_count, 6);
    assert_eq!(splits[1].chapter_count, 6);

    // Volume 1 retained its custom 11pt / 14.5pt typography across the re-split.
    let settings_v1 = session.get_volume_settings(1).unwrap();
    assert!((settings_v1.layout.font_size_pt - 11.0).abs() < 1e-6);
    assert!((settings_v1.layout.leading_pt - 14.5).abs() < 1e-6);

    // Overlapping splits rejected cleanly.
    let err = session
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "A".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(2)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "B".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2), NodeId(3)],
                include_toc: None,
                toc: None,
            },
        ])
        .expect_err("overlapping splits must fail");
    assert!(err.to_string().contains("overlapping splits"));

    // Auto-split with respect_containers=true keeps Volume I and Volume II unsplit across boundaries
    // and interpolates {n}, {total}, and {volume}.
    let auto = session
        .auto_split_volumes(
            None,
            60,
            Some("Saga"),
            Some("{volume} — Book {n} of {total}"),
            true,
        )
        .expect("auto split respecting containers");
    assert_eq!(auto.len(), 2);
    assert_eq!(auto[0].literary_containers, vec!["Volume I"]);
    assert_eq!(auto[1].literary_containers, vec!["Volume II"]);
    assert_eq!(auto[0].subtitle.as_deref(), Some("Volume I — Book 1 of 2"));

    // Out-of-range target_pages rejected.
    assert!(
        session
            .auto_split_volumes(None, 10, None, None, false)
            .is_err()
    );
    assert!(
        session
            .auto_split_volumes(None, 5000, None, None, false)
            .is_err()
    );
}

#[test]
fn boundary_validation_and_tampered_archive_rejection() {
    // Unknown keys strictly rejected on all patch/config types.
    assert!(serde_json::from_str::<TypographyPatch>(r#"{"toc": true}"#).is_err());
    assert!(serde_json::from_str::<TypographyPatch>(r#"{"bogus": 1}"#).is_err());
    assert!(serde_json::from_str::<ImpositionPatch>(r#"{"unknown": true}"#).is_err());
    assert!(serde_json::from_str::<ImageSpecPatch>(r#"{"bw": true}"#).is_err());
    assert!(
        serde_json::from_str::<DropCapStyle>(r#"{"mode": "typographic", "bogus": 9}"#).is_err()
    );

    let mut session = common::make_session(make_flat_work(2, 50), false).unwrap();

    // Pagination overflow clamps safely without panicking.
    assert!(
        session
            .inspect_structure(usize::MAX - 2, 100)
            .unwrap()
            .tree
            .is_empty()
    );
    assert!(
        session
            .read_chapter(NodeId(1), usize::MAX - 2, 100)
            .unwrap()
            .blocks
            .is_empty()
    );

    // Invalid physical / typographic values rejected cleanly.
    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    margin_inner_mm: Some(90.0),
                    margin_outer_mm: Some(90.0),
                    ..Default::default()
                },
            )
            .is_err()
    );
    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    font_size_pt: Some(f64::NAN),
                    ..Default::default()
                },
            )
            .is_err()
    );
    assert!(
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    sheets_per_signature: Some(0),
                    ..Default::default()
                },
            )
            .is_err()
    );
    assert!(
        session
            .set_imposition(
                1,
                ImpositionPatch {
                    sheets_per_signature: Some(usize::MAX / 4 + 1),
                    ..Default::default()
                },
            )
            .is_err()
    );

    // Tampered archive containing invalid layout is rejected on load.
    let mut bad_project = Project::from_work(make_flat_work(1, 20));
    bad_project.volumes[0].layout.leading_pt = 1.0; // below font_size_pt (10.0)
    let bad_archive = export_project_archive(&bad_project).unwrap();
    let mut fresh = QuireSession::new();
    assert!(fresh.load_project_archive(&bad_archive).is_err());
}

#[test]
fn oom_compile_guard_rejects_oversized_unsplit_volume() {
    // 460k words exceeds MAX_COMPILE_WORDS (450k) and must fail BEFORE invoking Typst.
    let huge_chapter = "word ".repeat(MAX_COMPILE_WORDS + 10_000);
    let work = Work {
        metadata: WorkMetadata {
            title: "Massive Webnovel".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Omnibus".into(),
            blocks: vec![Block::Paragraph(vec![Inline::Text(huge_chapter)])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let err = session
        .compile_and_inspect(1)
        .expect_err("oversized unsplit volume must be refused before Typst compile");
    assert!(matches!(err, SessionError::VolumeTooLarge { .. }));
}
