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
            blocks: vec![Block::paragraph(vec![Inline::Text(body.clone())])],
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
        ..Default::default()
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

    let tree = &session.project().unwrap().work().unwrap().tree;
    assert_eq!(tree[0].id, vol1);
    assert_eq!(tree[0].children[0].id, part_a);
    assert_eq!(tree[0].children[0].children.len(), 2);

    // Populated container cannot be reclassified to a non-container kind (must ungroup first).
    assert!(
        session
            .update_node(vol1, None, Some(NodeKind::Chapter))
            .is_err(),
        "reclassifying a container with children to chapter must fail"
    );

    // No-op update does not consume an undo slot.
    let before_undo = session.undo_depth();
    session.update_node(NodeId(5), None, None).unwrap();
    assert_eq!(session.undo_depth(), before_undo);

    // Ungroup Part A restores Ch 1 and Ch 2 directly into Volume 1 in exact order.
    let restored = session.ungroup_literary(part_a).expect("ungroup part_a");
    assert_eq!(restored, 2);
    let vol1_children: Vec<NodeId> = session.project().unwrap().work().unwrap().tree[0]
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

    // Out-of-reading-order (reversed) splits rejected cleanly.
    let rev_err = session
        .set_physical_splits(vec![PhysicalSplitSpec {
            title: "Reversed".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(3), NodeId(2), NodeId(1)],
            include_toc: None,
            toc: None,
        }])
        .expect_err("reversed node_ids must be rejected");
    assert!(rev_err.to_string().contains("reading order"));

    // Gapped splits surface an explicit warning about skipped/omitted chapters across split & inspect.
    let gapped = session
        .set_physical_splits(vec![PhysicalSplitSpec {
            title: "Gapped".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(3)],
            include_toc: None,
            toc: None,
        }])
        .expect("gapped split allowed with warning");
    assert!(gapped[0].estimated_signature_plan.total_sheets >= 1);
    assert!(
        gapped[0]
            .warnings
            .iter()
            .any(|w| w.contains("skips") && w.contains("2")),
        "gapped split must warn about skipped node 2: {:?}",
        gapped[0].warnings
    );
    let st_partial = session.inspect_structure(0, 10).unwrap();
    assert!(
        st_partial
            .warnings
            .iter()
            .any(|w| w.contains("not assigned to any physical volume")),
        "inspect_structure must surface unassigned chapters: {:?}",
        st_partial.warnings
    );
    // Identical re-split does not burn an undo slot.
    let undo_before_noop = session.undo_depth();
    session
        .set_physical_splits(vec![PhysicalSplitSpec {
            title: "Gapped".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(3)],
            include_toc: None,
            toc: None,
        }])
        .unwrap();
    assert_eq!(session.undo_depth(), undo_before_noop);

    // Auto-split restricted via node_ids warns on unassigned chapters, and preview_chapter
    // rejects a node outside the requested physical volume.
    let auto_sub = session
        .auto_split_volumes(Some(vec![NodeId(1), NodeId(2)]), 100, None, None, false)
        .unwrap();
    assert!(
        auto_sub[0]
            .warnings
            .iter()
            .any(|w| w.contains("not assigned to any physical volume")),
        "subset auto-split must warn on unassigned chapters: {:?}",
        auto_sub[0].warnings
    );
    assert!(
        session
            .preview_chapter(
                1,
                Some(NodeId(4)),
                1,
                quire_core::typeset::PreviewFormat::Svg
            )
            .is_err(),
        "preview_chapter must reject a node outside volume 1"
    );

    // Auto-split with respect_containers=true keeps Volume I and Volume II unsplit across boundaries
    // and interpolates {n}, {total}, and {volume}. The subset split above printed only chapters
    // 1-2, so the whole book is named explicitly.
    let auto = session
        .auto_split_volumes(
            Some(vec![v1, v2]),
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

    // Nullable double-option fields: explicit JSON `null` clears caption_override / scene_break_asset,
    // while omitted keys keep existing values.
    let clear_img: ImageSpecPatch = serde_json::from_str(r#"{"caption_override": null}"#).unwrap();
    assert_eq!(clear_img.caption_override, Some(None));
    let keep_img: ImageSpecPatch = serde_json::from_str(r#"{}"#).unwrap();
    assert_eq!(keep_img.caption_override, None);
    let clear_sb: TypographyPatch = serde_json::from_str(r#"{"scene_break_asset": null}"#).unwrap();
    assert_eq!(clear_sb.scene_break_asset, Some(None));

    // chapter_overrides merges partial patches (omitted fields stay intact), drops no-op entries,
    // and rejects unknown node IDs; empty typography patch does not burn undo slots.
    let undo_before = session.undo_depth();
    session
        .set_typography(1, TypographyPatch::default())
        .unwrap();
    assert_eq!(session.undo_depth(), undo_before);
    let merged1: TypographyPatch = serde_json::from_str(
        r#"{"chapter_overrides": {"1": {"leading_delta_pt": 0.3, "tracking_em": 0.01}}}"#,
    )
    .unwrap();
    let v1 = session.set_typography(1, merged1).unwrap();
    let ov1 = v1.layout.chapter_overrides.get(&NodeId(1)).unwrap();
    assert!((ov1.leading_delta_pt - 0.3).abs() < 1e-6);
    assert!((ov1.tracking_em - 0.01).abs() < 1e-6);

    // Partial update touching only leading_delta_pt preserves tracking_em!
    let merged2: TypographyPatch =
        serde_json::from_str(r#"{"chapter_overrides": {"1": {"leading_delta_pt": -0.2}}}"#)
            .unwrap();
    let v2 = session.set_typography(1, merged2).unwrap();
    let ov2 = v2.layout.chapter_overrides.get(&NodeId(1)).unwrap();
    assert!((ov2.leading_delta_pt - -0.2).abs() < 1e-6);
    assert!((ov2.tracking_em - 0.01).abs() < 1e-6);

    // Explicit clear via null removes the entry cleanly.
    let clear_ov: TypographyPatch =
        serde_json::from_str(r#"{"chapter_overrides": {"1": null}}"#).unwrap();
    let v3 = session.set_typography(1, clear_ov).unwrap();
    assert!(v3.layout.chapter_overrides.is_empty());

    // Empty no-op override `{}` does not leave a stale zero entry behind.
    let noop_ov: TypographyPatch =
        serde_json::from_str(r#"{"chapter_overrides": {"1": {}}}"#).unwrap();
    let v4 = session.set_typography(1, noop_ov).unwrap();
    assert!(v4.layout.chapter_overrides.is_empty());

    // VolumeEstimate carries exact author_line and gapped node_ids so UI dialogs round-trip faithfully.
    let mut split_session = common::make_session(make_flat_work(3, 20), false).unwrap();
    let split_ests = split_session
        .set_physical_splits(vec![PhysicalSplitSpec {
            title: "Custom Book".into(),
            subtitle: Some("Vol A".into()),
            author_line: Some("Clara Vellum, Ed.".into()),
            node_ids: vec![NodeId(1), NodeId(3)],
            include_toc: None,
            toc: None,
        }])
        .unwrap();
    assert_eq!(
        split_ests[0].author_line.as_deref(),
        Some("Clara Vellum, Ed.")
    );
    assert_eq!(split_ests[0].node_ids, vec![NodeId(1), NodeId(3)]);

    assert!(
        session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_overrides: [(NodeId(9999), Some(Default::default()))]
                        .into_iter()
                        .collect(),
                    ..Default::default()
                },
            )
            .is_err()
    );

    // Tampered archive containing invalid layout, bad version, or overlapping splits is rejected on load.
    let mut bad_project = Project::from_work(make_flat_work(2, 20));
    bad_project.volumes[0].layout.leading_pt = 1.0; // below font_size_pt (10.0)
    let bad_archive = export_project_archive(&bad_project).unwrap();
    let mut fresh = QuireSession::new();
    assert!(fresh.load_project_archive(&bad_archive).is_err());

    let mut bad_ver = Project::from_work(make_flat_work(2, 20));
    bad_ver.version = "2099.01.01".into();
    assert!(
        fresh
            .load_project_archive(&export_project_archive(&bad_ver).unwrap())
            .is_err()
    );

    let mut overlap = Project::from_work(make_flat_work(2, 20));
    let mut vol2 = overlap.volumes[0].clone();
    vol2.id = 2;
    overlap.volumes.push(vol2);
    assert!(
        fresh
            .load_project_archive(&export_project_archive(&overlap).unwrap())
            .is_err()
    );
}

#[test]
fn oom_compile_guard_rejects_oversized_extreme_layouts_and_bounds_giant_preview() {
    // 1) 460k words exceeds MAX_COMPILE_WORDS (450k) and must fail BEFORE invoking Typst.
    let work = Work {
        metadata: WorkMetadata {
            title: "Massive Webnovel".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Omnibus".into(),
            blocks: (0..250)
                .map(|_| Block::paragraph(vec![Inline::Text("word ".repeat(1_850))]))
                .collect(),
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    assert!(work.tree[0].word_count() > MAX_COMPILE_WORDS);
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let err = session
        .compile_and_inspect(1)
        .expect_err("oversized unsplit volume must be refused before Typst compile");
    assert!(matches!(err, SessionError::VolumeTooLarge { .. }));

    // Giant single-chapter preview_chapter MUST truncate safely instead of compiling 1000+ pages!
    let preview = session
        .preview_chapter(
            1,
            Some(NodeId(1)),
            2,
            quire_core::typeset::PreviewFormat::Svg,
        )
        .expect("giant chapter preview must stay bounded");
    assert_eq!(preview.rendered_pages, 2);
    assert!(
        preview.warnings.iter().any(|w| w.contains("truncated")),
        "expected truncation warning on giant chapter preview, got {:?}",
        preview.warnings
    );

    // 2) Extreme legal layout (70x70mm, 0 margins, 72pt font/leading) on 30k words MUST NOT
    // bypass the 1,500-page guard via bogus estimator floors!
    let Some(mut extreme) = common::make_session(make_flat_work(20, 1_500), true) else {
        return;
    };
    extreme
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(70.0),
                trim_height_mm: Some(70.0),
                margin_inner_mm: Some(0.0),
                margin_outer_mm: Some(0.0),
                margin_top_mm: Some(0.0),
                margin_bottom_mm: Some(0.0),
                font_size_pt: Some(72.0),
                leading_pt: Some(72.0),
                ..Default::default()
            },
        )
        .unwrap();
    let est = extreme.inspect_structure(0, 5).unwrap().volumes[0].estimated_pages;
    assert!(
        est > 5_000,
        "extreme 70x70mm 72pt layout must estimate >5,000 pages (not clamped low), got {est}"
    );
    assert!(matches!(
        extreme.compile_and_inspect(1),
        Err(SessionError::VolumeTooLarge { .. })
    ));

    // 3) Wide CJK text must not underestimate page counts by assuming 0.44em Latin width.
    let cjk_para = "装订书籍需要精确的排版和折页计算。".repeat(3_000); // 51,000 CJK chars
    let latin_para = "Bookbinding need.".repeat(3_000); // 51,000 Latin chars
    let make_script_work = |para: &str| Work {
        metadata: WorkMetadata {
            title: "Script".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(para.to_string())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let cjk_session = common::make_session(make_script_work(&cjk_para), false).unwrap();
    let latin_session = common::make_session(make_script_work(&latin_para), false).unwrap();
    let cjk_est = cjk_session.inspect_structure(0, 5).unwrap().volumes[0].estimated_pages;
    let latin_est = latin_session.inspect_structure(0, 5).unwrap().volumes[0].estimated_pages;
    assert!(
        cjk_est >= 35 && cjk_est >= latin_est * 2,
        "CJK wide chars must estimate >= 2x equal-char Latin ({cjk_est} vs {latin_est} est. pages)"
    );

    // 4) B2c-ko-01: auto_split_volumes(respect_containers: true) warns explicitly when an
    //    oversize container exceeds target_pages and must be split across physical volumes.
    let mut big_container_sess = common::make_session(make_flat_work(12, 3_500), false).unwrap();
    let all_ids: Vec<NodeId> = (1..=12).map(NodeId).collect();
    big_container_sess
        .group_literary(NodeKind::Volume, "Oversize Volume I".into(), &all_ids)
        .unwrap();
    let vols = big_container_sess
        .auto_split_volumes(None, 40, Some("Big Book"), None, true)
        .unwrap();
    assert!(
        vols.len() >= 2,
        "oversize container must split across >= 2 physical volumes"
    );
    assert!(
        vols.iter()
            .flat_map(|v| &v.warnings)
            .any(|w| w.contains("Oversize Volume I") && w.contains("exceeded target_pages")),
        "expected oversize container split warning, got {:?}",
        vols.iter().map(|v| &v.warnings).collect::<Vec<_>>()
    );
}

#[test]
fn imposition_plan_warnings_consistent_across_set_compile_impose_and_memory_profile_limits() {
    use quire_core::typeset::MemoryProfile;

    let Some(mut sess) = common::make_session(make_flat_work(6, 400), true) else {
        return;
    };

    // 1) Default A5-on-A4 imposition must NOT emit a noisy trim_marks warning.
    let compiled_default = sess.compile_and_inspect(1).unwrap();
    let imposed_default = sess.impose_volume(1).unwrap();
    assert!(
        !imposed_default
            .warnings
            .iter()
            .any(|w| w.contains("trim_marks")),
        "default A5-on-A4 imposition should not warn about trim_marks; got {:?}",
        imposed_default.warnings
    );
    assert!(compiled_default.total_pages >= 8);

    // 2) Overlapping page_range + excess custom_signatures must warn in set_imposition, compile_book, AND impose_pdf.
    let updated = sess
        .set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(Some("1-4, 3-6".into())),
                custom_signatures: Some(Some(vec![4, 4])),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        updated
            .warnings
            .iter()
            .any(|w| w.contains("duplicate page")),
        "set_imposition should report duplicate page_range warning: {:?}",
        updated.warnings
    );
    assert!(
        updated
            .warnings
            .iter()
            .any(|w| w.contains("extra blank sheet")),
        "set_imposition should report excess custom_signatures warning: {:?}",
        updated.warnings
    );

    let diag = sess.compile_and_inspect(1).unwrap();
    assert!(
        diag.warnings.iter().any(|w| w.contains("duplicate page")),
        "compile_book should report duplicate page_range warning: {:?}",
        diag.warnings
    );
    assert!(
        diag.warnings
            .iter()
            .any(|w| w.contains("extra blank sheet")),
        "compile_book should report excess custom_signatures warning: {:?}",
        diag.warnings
    );

    let imp = sess.impose_volume(1).unwrap();
    assert!(imp.warnings.iter().any(|w| w.contains("duplicate page")));
    assert!(imp.warnings.iter().any(|w| w.contains("extra blank sheet")));

    // 3) LowMemory profile tightens the single-volume compile guardrail to 150k words / 500 est. pages.
    let Some(mut medium) = common::make_session(make_flat_work(10, 18_000), true) else {
        return;
    };
    medium.set_memory_profile(MemoryProfile::LowMemory);
    assert_eq!(medium.memory_profile(), MemoryProfile::LowMemory);
    let err = medium
        .compile_and_inspect(1)
        .expect_err("180k words must exceed LowMemory 150k-word ceiling");
    assert!(matches!(
        err,
        SessionError::VolumeTooLarge {
            max_words: 150_000,
            max_pages: 500,
            ..
        }
    ));
}

#[test]
fn physical_splits_carry_settings_by_shared_chapters_not_position() {
    let mut session = common::make_session(make_flat_work(6, 400), false).unwrap();
    let split = |title: &str, ids: &[u32]| PhysicalSplitSpec {
        title: title.into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: None,
        toc: None,
    };
    session
        .set_physical_splits(vec![
            split("Book 1", &[1, 2, 3]),
            split("Book 2", &[4, 5, 6]),
        ])
        .unwrap();
    for (vid, size, margin, caliper) in [(1, 10.0, 15.0, 0.08), (2, 13.5, 22.0, 0.12)] {
        session
            .set_typography(
                vid,
                TypographyPatch {
                    font_size_pt: Some(size),
                    margin_inner_mm: Some(margin),
                    ..Default::default()
                },
            )
            .unwrap();
        session
            .set_imposition(
                vid,
                ImpositionPatch {
                    paper_caliper_mm: Some(caliper),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let assert_book2_settings = |session: &QuireSession, vid: u32| {
        let s = session.get_volume_settings(vid).unwrap();
        assert!(
            (s.layout.font_size_pt - 13.5).abs() < 1e-6,
            "{}",
            s.layout.font_size_pt
        );
        assert!((s.layout.margin_inner_mm - 22.0).abs() < 1e-6);
        assert!((s.paper_caliper_mm - 0.12).abs() < 1e-9);
    };

    // Deleting Book 1 leaves Book 2 as the only book; it keeps its own settings.
    session
        .set_physical_splits(vec![split("Book 2", &[4, 5, 6])])
        .unwrap();
    assert_book2_settings(&session, 1);

    // Splitting that book in two: both halves inherit from it.
    session
        .set_physical_splits(vec![split("Book 2a", &[4, 5]), split("Book 2b", &[6])])
        .unwrap();
    assert_book2_settings(&session, 1);
    assert_book2_settings(&session, 2);

    // A new book with no shared chapters falls back to the volume at its position.
    session
        .set_physical_splits(vec![split("Front", &[1, 2]), split("Back", &[4, 5, 6])])
        .unwrap();
    assert_book2_settings(&session, 1);
    assert_book2_settings(&session, 2);
}

#[test]
fn auto_split_without_node_ids_keeps_manual_chapter_exclusions() {
    let mut session = common::make_session(make_flat_work(8, 4000), false).unwrap();
    assert!(session.toggle_node_excluded(NodeId(3)).unwrap());
    let printed = |session: &QuireSession| -> Vec<NodeId> {
        session
            .project()
            .unwrap()
            .volumes
            .iter()
            .flat_map(|v| v.node_ids.iter().copied())
            .collect()
    };
    let expected: Vec<NodeId> = [1, 2, 4, 5, 6, 7, 8].into_iter().map(NodeId).collect();
    assert_eq!(printed(&session), expected);

    for _ in 0..2 {
        let vols = session
            .auto_split_volumes(None, 40, None, None, false)
            .unwrap();
        assert!(vols.len() >= 2, "expected a multi-book split");
        assert_eq!(
            printed(&session),
            expected,
            "re-running auto-split must not pull excluded chapter 3 back in"
        );
    }
}

#[test]
fn set_imposition_reports_the_compiled_plan_not_the_word_count_estimate() {
    use quire_core::impose::plan_signatures_for_document;

    let Some(mut sess) = common::make_session(make_flat_work(6, 400), true) else {
        return;
    };
    // Before a compile there is no compiled plan to report; callers use the estimate.
    let before = sess
        .set_imposition(
            1,
            ImpositionPatch {
                fold_marks: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(before.compiled_signature_plan.is_none());
    assert!(before.compiled_spine_mm.is_none());

    let compiled = sess.compile_and_inspect(1).unwrap();
    let updated = sess
        .set_imposition(
            1,
            ImpositionPatch {
                sheets_per_signature: Some(2),
                ..Default::default()
            },
        )
        .unwrap();
    let plan = updated
        .compiled_signature_plan
        .clone()
        .expect("a compiled volume reports its replanned signatures");
    assert_eq!(plan.logical_pages, compiled.total_pages);
    assert_eq!(
        plan,
        plan_signatures_for_document(compiled.total_pages, &updated.imposition)
    );
    assert!(updated.compiled_spine_mm.is_some_and(|mm| mm > 0.0));
}

#[test]
fn set_imposition_refreshes_compiled_imposition_warnings() {
    let Some(mut sess) = common::make_session(make_flat_work(6, 400), true) else {
        return;
    };
    let compiled = sess.compile_and_inspect(1).unwrap();
    assert!(compiled.total_pages >= 4, "fixture must span several pages");
    let has = |warnings: &[String], prefix: &str| warnings.iter().any(|w| w.starts_with(prefix));

    // One 1-sheet signature cannot hold the book: the engine pads with trailing signatures.
    let short = sess
        .set_imposition(
            1,
            ImpositionPatch {
                custom_signatures: Some(Some(vec![1])),
                ..Default::default()
            },
        )
        .unwrap();
    let warnings = short
        .compiled_warnings
        .expect("a compiled volume reports its compiled warnings");
    assert!(has(&warnings, "custom_signatures sums to "), "{warnings:?}");

    // Fixing the schedule clears its warning; a duplicating page range raises its own.
    let dup = sess
        .set_imposition(
            1,
            ImpositionPatch {
                custom_signatures: Some(None),
                page_range: Some(Some("1-2,2".into())),
                ..Default::default()
            },
        )
        .unwrap();
    let warnings = dup.compiled_warnings.unwrap();
    assert!(
        !has(&warnings, "custom_signatures sums to "),
        "{warnings:?}"
    );
    assert!(has(&warnings, "page_range selects "), "{warnings:?}");

    let fixed = sess
        .set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let warnings = fixed.compiled_warnings.unwrap();
    assert!(!has(&warnings, "page_range selects "), "{warnings:?}");
    // The view matches what a fresh compile reports for the same settings.
    assert_eq!(warnings, sess.compile_and_inspect(1).unwrap().warnings);
}

/// EPUB pages are typeset upright: a stored `source_rotation` is kept but never turns them.
#[test]
fn source_rotation_is_ignored_for_typeset_epub_volumes() {
    use quire_core::impose::SourceRotation;

    let Some(mut sess) = common::make_session(make_flat_work(2, 300), true) else {
        return;
    };
    let upright = sess.impose_volume(1).unwrap();
    let settings = sess
        .set_imposition(
            1,
            ImpositionPatch {
                source_rotation: Some(SourceRotation::Cw90),
                ..Default::default()
            },
        )
        .expect("an EPUB project accepts the stored value");
    assert_eq!(settings.imposition.source_rotation, SourceRotation::Cw90);
    let imposed = sess.impose_volume(1).unwrap();
    assert_eq!(imposed.scale_factor, upright.scale_factor);
    assert_eq!(imposed.pdf_bytes.len(), upright.pdf_bytes.len());
}

#[test]
fn core_validation_formats_extreme_floats_compactly() {
    use quire_core::impose::{ImpositionPreviewQuery, ImpositionSpec, preview_imposition};
    use quire_core::model::{ImageSpec, LayoutSpec};

    let assert_compact = |err: String, expected_token: &str| {
        assert!(
            err.contains(expected_token),
            "expected compact token {expected_token:?} in: {err}"
        );
        assert!(
            !err.contains("00000000000000000000"),
            "validation error expanded huge float: {err}"
        );
        assert!(
            err.len() <= 140,
            "validation error too long ({}): {err}",
            err.len()
        );
    };

    let layout = LayoutSpec {
        trim_width_mm: 1e308,
        ..Default::default()
    };
    assert_compact(layout.validate(None, None).unwrap_err(), "1e308");

    let layout_nan = LayoutSpec {
        font_size_pt: f64::NAN,
        ..Default::default()
    };
    assert_compact(layout_nan.validate(None, None).unwrap_err(), "NaN");

    let layout_inf = LayoutSpec {
        margin_inner_mm: f64::NEG_INFINITY,
        ..Default::default()
    };
    assert_compact(layout_inf.validate(None, None).unwrap_err(), "-inf");

    let img = ImageSpec {
        width_percent: 1e308,
        ..Default::default()
    };
    assert_compact(img.validate().unwrap_err(), "1e308");

    let img_contrast = ImageSpec {
        contrast: 1e-6,
        ..Default::default()
    };
    assert_compact(img_contrast.validate().unwrap_err(), "1e-6");

    let imp = ImpositionSpec {
        sheet_width_mm: 1e308,
        ..Default::default()
    };
    assert_compact(imp.validate().unwrap_err(), "1e308");

    let mut imp_sm = ImpositionSpec::default();
    imp_sm.sewing_marks.margin_mm = 1e308;
    assert_compact(imp_sm.validate().unwrap_err(), "1e308");

    let preview_err = preview_imposition(
        &ImpositionSpec::default(),
        &ImpositionPreviewQuery {
            source_page_w_mm: Some(1e308),
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_compact(preview_err, "1e308");
}

#[test]
fn large_3000_chapter_structure_ops_and_dense_running_headers_stay_linear_and_accurate() {
    // 1. 3,000-chapter book partitioned across 30 physical volumes exercises Project::validate,
    //    group_literary_nodes, set_physical_splits, and toggle_node_excluded without O(V*N)/O(M*N).
    let work = make_flat_work(3_000, 10);
    let mut session = common::make_session(work, false).unwrap();

    let group_ids: Vec<NodeId> = (1..=100).map(NodeId).collect();
    let container_id = session
        .group_literary(NodeKind::Volume, "Arc 1".into(), &group_ids)
        .expect("group 100 chapters cleanly");

    let mut specs = Vec::with_capacity(30);
    specs.push(PhysicalSplitSpec {
        title: "Book 1".into(),
        subtitle: None,
        author_line: None,
        node_ids: vec![container_id],
        include_toc: Some(false),
        toc: None,
    });
    for b in 1..30u32 {
        let start = b * 100 + 1;
        let end = (b + 1) * 100;
        specs.push(PhysicalSplitSpec {
            title: format!("Book {}", b + 1),
            subtitle: None,
            author_line: None,
            node_ids: (start..=end).map(NodeId).collect(),
            include_toc: Some(false),
            toc: None,
        });
    }
    let vols = session
        .set_physical_splits(specs)
        .expect("30-volume split succeeds");
    assert_eq!(vols.len(), 30);
    session
        .project()
        .unwrap()
        .validate()
        .expect("valid project");

    assert!(session.toggle_node_excluded(NodeId(1500)).unwrap());
    assert!(!session.toggle_node_excluded(NodeId(1500)).unwrap());
    session.project().unwrap().validate().expect("still valid");

    // 2. Chapter-dense compile with Recto chapter starts and running headers exercises binary-search
    //    marker lookups on blank verso pages, chapter openers, and odd continuation pages.
    let dense_work = make_flat_work(40, 260);
    let Some(mut dense_sess) = common::make_session(dense_work, true) else {
        return;
    };
    dense_sess
        .set_typography(
            1,
            TypographyPatch {
                running_headers: Some(true),
                chapter_start: Some(quire_core::model::ChapterStart::Recto),
                ..Default::default()
            },
        )
        .unwrap();
    let diag = dense_sess.compile_and_inspect(1).unwrap();
    assert!(
        diag.total_pages >= 80,
        "expected >=80 pages, got {}",
        diag.total_pages
    );
}

#[test]
fn ungroup_refuses_direct_blocks_or_reclassified_leaves_and_ids_stay_monotonic() {
    use quire_core::model::{AssetId, PageArtworkFit, PageArtworkFramingPatch};
    use quire_core::session::ChapterOverridePatch;

    // 1. Leaf chapter reclassified to Part/Volume/Book cannot be ungrouped (no text loss / empty tree).
    let mut single = common::make_session(make_flat_work(1, 20), false).unwrap();
    single
        .update_node(NodeId(1), None, Some(NodeKind::Part))
        .expect("reclassify leaf to Part");
    let err = single
        .ungroup_literary(NodeId(1))
        .expect_err("reclassified leaf must refuse ungroup");
    assert!(
        err.to_string().contains("direct content blocks"),
        "unexpected error: {err}"
    );
    single
        .project()
        .unwrap()
        .validate()
        .expect("project remains valid");

    // 2. Container with direct intro blocks AND children also refuses ungroup.
    let mut work_with_intro = make_flat_work(2, 15);
    let children = std::mem::take(&mut work_with_intro.tree);
    work_with_intro.tree.push(LiteraryNode {
        id: NodeId(10),
        kind: NodeKind::Part,
        title: "Part I".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text(
            "Opening epigraph for Part I.".into(),
        )])],
        children,
    });
    let intro_err = quire_core::structure::ungroup_literary_node(&mut work_with_intro, NodeId(10))
        .expect_err("container with direct blocks must refuse ungroup");
    assert!(intro_err.contains("direct content blocks"));
    let mut intro_proj = Project::from_work(work_with_intro);
    intro_proj.volumes[0].node_ids = vec![NodeId(10)];
    let intro_bytes = export_project_archive(&intro_proj).unwrap();
    let mut intro_sess = QuireSession::new();
    intro_sess.load_project_archive(&intro_bytes).unwrap();
    let sess_intro_err = intro_sess
        .ungroup_literary(NodeId(10))
        .expect_err("session ungroup must refuse container with direct blocks");
    assert!(sess_intro_err.to_string().contains("direct content blocks"));

    // 3. Monotonic NodeId + orphaned map pruning across ungroup -> archive roundtrip -> regroup.
    let mut session = common::make_session(make_flat_work(4, 20), false).unwrap();
    let png = [
        137u8, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8,
        2, 0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 12, 73, 68, 65, 84, 8, 215, 99, 248, 207, 192, 0,
        0, 3, 1, 1, 0, 24, 221, 141, 176, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let aid = AssetId("div-art".into());
    session
        .add_custom_asset("div-art", "image/png", png.to_vec())
        .unwrap();

    let first_id = session
        .group_literary(NodeKind::Part, "Part One".into(), &[NodeId(1), NodeId(2)])
        .unwrap();
    assert_eq!(first_id, NodeId(5));

    let mut div_assets = std::collections::BTreeMap::new();
    div_assets.insert(first_id, Some(aid.clone()));
    let mut div_framings = std::collections::BTreeMap::new();
    div_framings.insert(
        first_id,
        Some(PageArtworkFramingPatch {
            fit: Some(PageArtworkFit::Cover),
            ..Default::default()
        }),
    );
    let mut ch_overrides = std::collections::BTreeMap::new();
    ch_overrides.insert(
        first_id,
        Some(ChapterOverridePatch {
            leading_delta_pt: Some(-0.2),
            ..Default::default()
        }),
    );
    session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_assets: div_assets,
                divider_page_framings: div_framings,
                chapter_overrides: ch_overrides,
                ..Default::default()
            },
        )
        .unwrap();

    session.ungroup_literary(first_id).unwrap();
    let vol = &session.project().unwrap().volumes[0];
    assert!(!vol.layout.divider_page_assets.contains_key(&first_id));
    assert!(!vol.layout.divider_page_framings.contains_key(&first_id));
    assert!(!vol.layout.chapter_overrides.contains_key(&first_id));
    assert!(!vol.layout.keep_with_next_blocks.contains_key(&first_id));

    // Archive roundtrip preserves monotonic next_node_id.
    let bytes = export_project_archive(session.project().unwrap()).unwrap();
    let mut session2 = QuireSession::new();
    session2.load_project_archive(&bytes).unwrap();
    session2.project().unwrap().validate().unwrap();
    let second_id = session2
        .group_literary(NodeKind::Part, "Part Fresh".into(), &[NodeId(1), NodeId(2)])
        .unwrap();
    assert!(
        second_id.0 > first_id.0,
        "regrouped container must receive a fresh monotonic ID (got {}, prev {})",
        second_id.0,
        first_id.0
    );
}

#[test]
fn randomized_structure_sequences_always_preserve_reloadable_validity() {
    use quire_core::archive::import_project_archive;

    let mut seed: u64 = 0x5EED_CAFE_1234_5678;
    let mut next_rand = || -> u64 {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        seed >> 16
    };

    let kinds = [
        NodeKind::Part,
        NodeKind::Volume,
        NodeKind::Book,
        NodeKind::Chapter,
        NodeKind::FrontMatter,
        NodeKind::BackMatter,
    ];

    let mut session = common::make_session(make_flat_work(6, 12), false).unwrap();
    let original_leaf_ids: Vec<NodeId> = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .reading_order_nodes()
        .into_iter()
        .map(|n| n.id)
        .collect();
    let mut allocated_ids: std::collections::HashSet<NodeId> =
        original_leaf_ids.iter().copied().collect();

    for step in 0..80 {
        let all_ids: Vec<NodeId> = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .node_map()
            .keys()
            .copied()
            .collect();
        let op = next_rand() % 3;
        match op {
            0 => {
                // Group a random slice of top-level or nested siblings.
                let tree_ids: Vec<NodeId> = session
                    .project()
                    .unwrap()
                    .work()
                    .unwrap()
                    .tree
                    .iter()
                    .map(|n| n.id)
                    .collect();
                if !tree_ids.is_empty() {
                    let start = (next_rand() as usize) % tree_ids.len();
                    let len = 1 + ((next_rand() as usize) % (tree_ids.len() - start).min(3));
                    let kind = kinds[(next_rand() as usize) % 3];
                    if let Ok(new_id) = session.group_literary(
                        kind,
                        format!("G{step}"),
                        &tree_ids[start..start + len],
                    ) {
                        assert!(
                            allocated_ids.insert(new_id),
                            "group_literary reused NodeId {} at step {step}",
                            new_id.0
                        );
                    }
                }
            }
            1 => {
                // Attempt ungroup on any existing node (leaves, reclassified leaves, or containers).
                let target = all_ids[(next_rand() as usize) % all_ids.len()];
                let _ = session.ungroup_literary(target);
            }
            _ => {
                // Attempt update (rename and/or reclassify) on any existing node.
                let target = all_ids[(next_rand() as usize) % all_ids.len()];
                let kind = kinds[(next_rand() as usize) % kinds.len()];
                let _ = session.update_node(target, Some(format!("N{step}")), Some(kind));
            }
        }

        let current_leaves: Vec<NodeId> = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(
            current_leaves, original_leaf_ids,
            "leaf nodes must stay intact and in reading order at step {step}"
        );
        session
            .project()
            .unwrap()
            .validate()
            .unwrap_or_else(|e| panic!("project invalid at step {step}: {e}"));

        if step % 16 == 15 {
            let bytes = export_project_archive(session.project().unwrap()).unwrap();
            let reloaded = import_project_archive(&bytes)
                .unwrap_or_else(|e| panic!("archive reload failed at step {step}: {e}"));
            reloaded.validate().unwrap();
        }
    }
}

#[test]
fn wave1a_contracts_bounds_stale_preview_splits_images_and_special_pages() {
    use quire_core::command::{
        CoreCommand, CoreOutput, EditTextCommand, NudgeTrailingPagesArgs, PhysicalSplitsCommand,
        PreviewChapterArgs,
    };
    use quire_core::edit::{ReplaceOptions, SampleWindow, SmartTypographyOptions};
    use quire_core::error::ErrorCode;
    use quire_core::images::{DPI_LOW_THRESHOLD, DPI_OK_THRESHOLD, ImageHeldBy};
    use quire_core::model::ContractBounds;
    use quire_core::typeset::{PreviewFormat, PreviewPageKind};

    // 1. ContractBounds & BO-C2 metadata on StructureReport and VolumeSettingsView.
    let mut work = make_flat_work(6, 120);
    // Add an image in Chapter 1 so IL-R1 / IL-R3 / IL-R5 are exercised too.
    let png = common::make_png(100, 100);
    let img_id = work
        .assets
        .insert("OEBPS/images/fig1.png", "image/png", png);
    work.tree[0].blocks.push(Block::Image {
        asset_id: img_id.clone(),
        alt: "Figure".into(),
        caption: Some("Caption".into()),
    });
    // Add a short FrontMatter preface before two identical-titled Parts to exercise SP-6 & SP-7.
    work.tree.insert(
        0,
        LiteraryNode {
            id: NodeId(100),
            kind: NodeKind::FrontMatter,
            title: "Preface".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "A brief opening note for the binder.".into(),
            )])],
            children: Vec::new(),
        },
    );

    let mut session = common::make_session(work, true).unwrap();
    // Group chapters 1..=3 into "Interlude" and 4..=6 into a second container ALSO titled "Interlude".
    let part_a = session
        .group_literary(
            NodeKind::Part,
            "Interlude".into(),
            &[NodeId(1), NodeId(2), NodeId(3)],
        )
        .unwrap();
    let part_b = session
        .group_literary(
            NodeKind::Part,
            "Interlude".into(),
            &[NodeId(4), NodeId(5), NodeId(6)],
        )
        .unwrap();

    let st = session.inspect_structure(0, 50).unwrap();
    assert_eq!(st.bounds, ContractBounds::current());
    assert_eq!(st.bounds.nudge.max_leading_delta_pt.max, 1.2);
    assert_eq!(st.bounds.nudge.max_tracking_em.max, 0.025);
    assert_eq!(st.bounds.split_target_pages.min, 24);
    assert_eq!(st.bounds.split_target_pages.max, 1200);
    assert_eq!(st.bounds.split_target_pages.default, 300);
    assert_eq!(st.state_version, session.state_version());
    // CI-6: NodeSummary carries opening_letter from core.
    assert_eq!(st.tree[0].opening_letter.as_deref(), Some("A"));

    // BO-C2: VolumeSettingsView exposes effective_chapter_break_space_mm (floored to 2.0) and title_page_lines.
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_break_space_mm: Some(0.5),
                ..Default::default()
            },
        )
        .unwrap();
    let vs = session.get_volume_settings(1).unwrap();
    assert_eq!(vs.bounds, ContractBounds::current());
    assert_eq!(vs.effective_chapter_break_space_mm, 2.0);
    let tpl = vs.title_page_lines.expect("title_page_lines for EPUB");
    assert_eq!(tpl.title, "Structured Saga");
    assert_eq!(tpl.author.as_deref(), Some("Binder"));

    // IL-R1, IL-R3, IL-R5: inspect_images populates limits, export_name, and caches intrinsic dims.
    let imgs = session.inspect_images(1).unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].export_name.as_deref(), Some("fig1.png"));
    let lim = imgs[0].limits.as_ref().expect("IL-R1 limits present");
    assert_eq!(lim.dpi_marks.len(), 2);
    assert_eq!(lim.dpi_marks[0].dpi, DPI_OK_THRESHOLD);
    assert_eq!(lim.dpi_marks[1].dpi, DPI_LOW_THRESHOLD);
    assert!(lim.dpi_marks[1].is_cap);
    assert_eq!(lim.held_by, ImageHeldBy::NaturalDpi);
    assert!(
        session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .assets
            .get(&img_id)
            .unwrap()
            .has_cached_intrinsic_dims(),
        "IL-R5 intrinsic dims must be cached after first read"
    );

    // CI-3 & CI-6 on compiled BookDiagnostics.
    let diag = session.compile_and_inspect(1).unwrap();
    assert!(!diag.image_warnings.is_empty());
    assert!(
        diag.image_warnings[0].page.is_some(),
        "CI-3 compiled image warning must carry printed page"
    );
    assert_eq!(
        diag.chapters
            .iter()
            .find(|c| c.node_id == NodeId(100))
            .and_then(|c| c.opening_letter.as_deref()),
        Some("A")
    );

    // CI-1: unified nudge range rejects values > 1.2 pt or > 0.025 em instead of silently clamping.
    let nudge_lead_err = session
        .execute(CoreCommand::NudgeTrailingPages(NudgeTrailingPagesArgs {
            volume_id: 1,
            max_leading_delta_pt: 1.5,
            max_tracking_em: 0.01,
            dry_run: true,
            expected_state_version: None,
        }))
        .err()
        .expect("1.5 pt exceeds unified 1.2 pt nudge ceiling");
    assert_eq!(nudge_lead_err.code(), ErrorCode::InvalidInput);
    let nudge_track_err = session
        .execute(CoreCommand::NudgeTrailingPages(NudgeTrailingPagesArgs {
            volume_id: 1,
            max_leading_delta_pt: 0.5,
            max_tracking_em: 0.03,
            dry_run: true,
            expected_state_version: None,
        }))
        .err()
        .expect("0.03 em exceeds unified 0.025 em nudge ceiling");
    assert_eq!(nudge_track_err.code(), ErrorCode::InvalidInput);

    // Named page selector on preview_chapter: TitlePage, DividerPage, EndPage.
    for (kind, nid) in [
        (PreviewPageKind::TitlePage, None),
        (PreviewPageKind::DividerPage, Some(part_a)),
        (PreviewPageKind::EndPage, None),
    ] {
        let out = session
            .execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
                volume_id: 1,
                node_id: nid,
                max_pages: 1,
                page_offset: 0,
                allow_unassigned: false,
                format: PreviewFormat::Svg,
                page_kind: Some(kind),
            }))
            .expect("special page preview succeeds");
        let CoreOutput::ChapterPreview(prev) = out else {
            panic!("expected ChapterPreview");
        };
        assert_eq!(prev.rendered_pages, 1);
        assert_eq!(prev.svgs.len(), 1);
        assert!(prev.svgs[0].contains("<svg"));
    }

    // SP-1..SP-10: Dry-run auto-split packs Preface + both Parts up to target without mutating,
    // keys groups by NodeId (distinct part_a != part_b despite identical titles), and returns state_version.
    let ver_before = session.state_version();
    let undo_before = session.undo_depth();
    let CoreOutput::PhysicalSplitsPreview(preview) = session
        .execute(CoreCommand::SetPhysicalSplits(
            PhysicalSplitsCommand::Auto {
                node_ids: None,
                target_pages: 300,
                title_prefix: None,
                subtitle_pattern: Some("Book {n}".into()),
                respect_containers: true,
                dry_run: true,
                expected_state_version: None,
            },
        ))
        .unwrap()
    else {
        panic!("expected PhysicalSplitsPreview");
    };
    assert_eq!(session.state_version(), ver_before);
    assert_eq!(session.undo_depth(), undo_before);
    assert_eq!(preview.state_version, ver_before);
    // SP-7: short Preface + small Parts pack into ONE book at target 300pp instead of 3 tiny books.
    assert_eq!(preview.volumes.len(), 1);
    assert!(preview.suggestion.is_some());
    // SP-6: distinct group_ids despite identical titles "Interlude".
    let leaf1 = preview
        .leaves
        .iter()
        .find(|l| l.node_id == NodeId(1))
        .unwrap();
    let leaf4 = preview
        .leaves
        .iter()
        .find(|l| l.node_id == NodeId(4))
        .unwrap();
    assert_eq!(leaf1.group_id, Some(part_a));
    assert_eq!(leaf4.group_id, Some(part_b));
    assert_ne!(leaf1.group_id, leaf4.group_id);

    // StalePreview guard on replace, smart_typography, and set_physical_splits.
    let dry_rep = session
        .replace_text_with(
            None,
            "bindery",
            "atelier",
            &ReplaceOptions {
                case_sensitive: true,
                include_titles: false,
                whole_word: true,
                samples: SampleWindow::default(),
            },
            true,
        )
        .unwrap();
    let dry_ver = dry_rep.state_version;
    // Mutate project to advance state_version.
    session
        .update_node(NodeId(100), Some("Opening Note".into()), None)
        .unwrap();
    assert_ne!(session.state_version(), dry_ver);

    let stale_rep = session
        .execute(CoreCommand::EditText(EditTextCommand::Replace {
            scope_node_ids: None,
            find: "bindery".into(),
            replace: "atelier".into(),
            options: ReplaceOptions {
                case_sensitive: true,
                include_titles: false,
                whole_word: true,
                samples: SampleWindow::default(),
            },
            dry_run: false,
            expected_state_version: Some(dry_ver),
        }))
        .err()
        .expect("stale replace must fail with StalePreview");
    assert_eq!(stale_rep.code(), ErrorCode::StalePreview);

    let stale_smart = session
        .execute(CoreCommand::EditText(EditTextCommand::SmartTypography {
            scope_node_ids: None,
            options: SmartTypographyOptions::default(),
            dry_run: false,
            expected_state_version: Some(dry_ver),
        }))
        .err()
        .expect("stale smart_typography must fail with StalePreview");
    assert_eq!(stale_smart.code(), ErrorCode::StalePreview);

    let stale_split = session
        .execute(CoreCommand::SetPhysicalSplits(
            PhysicalSplitsCommand::Explicit {
                splits: vec![PhysicalSplitSpec {
                    title: "Structured Saga".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(100), part_a, part_b],
                    include_toc: None,
                    toc: None,
                }],
                subtitle_pattern: Some("Vol {n}".into()),
                dry_run: false,
                expected_state_version: Some(dry_ver),
            },
        ))
        .err()
        .expect("stale set_physical_splits must fail with StalePreview");
    assert_eq!(stale_split.code(), ErrorCode::StalePreview);

    // Matching current state_version succeeds and renders SP-4 explicit subtitle_pattern.
    let current_ver = session.state_version();
    let CoreOutput::PhysicalSplits(applied) = session
        .execute(CoreCommand::SetPhysicalSplits(
            PhysicalSplitsCommand::Explicit {
                splits: vec![PhysicalSplitSpec {
                    title: "Structured Saga".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(100), part_a, part_b],
                    include_toc: None,
                    toc: None,
                }],
                subtitle_pattern: Some("Vol {n} of {total}".into()),
                dry_run: false,
                expected_state_version: Some(current_ver),
            },
        ))
        .unwrap()
    else {
        panic!("expected PhysicalSplits");
    };
    assert_eq!(applied[0].subtitle.as_deref(), Some("Vol 1 of 1"));

    // SP-9 performance ratchet: 200 dry-run split previews on a 3,000-chapter book stay fast via LeafEstimateTable cache.
    let mut big_sess = common::make_session(make_flat_work(3_000, 10), false).unwrap();
    let all_ids: Vec<NodeId> = (1..=3_000).map(NodeId).collect();
    let t0 = std::time::Instant::now();
    for split_at in 0..200 {
        let cut = 500 + split_at * 5;
        let rep = big_sess
            .preview_physical_splits(
                vec![
                    PhysicalSplitSpec {
                        title: "Saga".into(),
                        subtitle: Some("Book 1".into()),
                        author_line: None,
                        node_ids: all_ids[..cut].to_vec(),
                        include_toc: None,
                        toc: None,
                    },
                    PhysicalSplitSpec {
                        title: "Saga".into(),
                        subtitle: Some("Book 2".into()),
                        author_line: None,
                        node_ids: all_ids[cut..].to_vec(),
                        include_toc: None,
                        toc: None,
                    },
                ],
                None,
            )
            .unwrap();
        assert_eq!(rep.volumes.len(), 2);
    }
    assert!(
        t0.elapsed().as_secs_f64() < 5.0,
        "200 split previews on 3,000 chapters took {:?} (expected cached table arithmetic)",
        t0.elapsed()
    );
}

#[test]
fn wave1a_audit_regression_invariants() {
    use quire_core::command::{CoreCommand, PhysicalSplitsCommand, PreviewChapterArgs};
    use quire_core::error::ErrorCode;
    use quire_core::typeset::{PreviewFormat, PreviewPageKind};

    // W1A-03 & W1A-04: preview/apply parity on empty-title validation, per-volume layout
    // estimation, and skip warnings.
    let mut sess = common::make_session(make_flat_work(6, 180), true).unwrap();
    // 1. Empty title without subtitle_pattern fails identically on preview and apply.
    let bad_specs = vec![PhysicalSplitSpec {
        title: "   ".into(),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(1), NodeId(2)],
        include_toc: None,
        toc: None,
    }];
    let prev_err = sess
        .preview_physical_splits(bad_specs.clone(), None)
        .expect_err("empty title without subtitle_pattern must fail on preview");
    let apply_err = sess
        .set_physical_splits_with_options(bad_specs, None, None)
        .expect_err("empty title without subtitle_pattern must fail on apply");
    assert_eq!(prev_err.code(), ErrorCode::InvalidInput);
    assert_eq!(apply_err.code(), ErrorCode::InvalidInput);

    // 2. Skip warning parity between preview and apply when a chapter inside a span is skipped.
    let gapped_specs = vec![PhysicalSplitSpec {
        title: "Gapped".into(),
        subtitle: Some("Book 1".into()),
        author_line: None,
        node_ids: vec![NodeId(1), NodeId(3), NodeId(4), NodeId(5), NodeId(6)],
        include_toc: None,
        toc: None,
    }];
    let prev_gap = sess
        .preview_physical_splits(gapped_specs.clone(), None)
        .unwrap();
    let apply_gap = sess
        .set_physical_splits_with_options(gapped_specs, None, None)
        .unwrap();
    assert!(
        prev_gap.volumes[0]
            .warnings
            .iter()
            .any(|w| w.contains("skips 1 non-boilerplate")),
        "preview must emit span-skip warning: {:?}",
        prev_gap.volumes[0].warnings
    );
    assert_eq!(
        prev_gap.volumes[0].warnings.len(),
        prev_gap.volumes[0].structured_warnings.len(),
        "preview warnings and structured_warnings must stay in parity"
    );
    assert_eq!(
        apply_gap[0].warnings.len(),
        apply_gap[0].structured_warnings.len(),
        "apply warnings and structured_warnings must stay in parity"
    );
    assert_eq!(prev_gap.volumes[0].warnings, apply_gap[0].warnings);

    // 3. Per-volume layout estimation: give Volume 2 a larger font size (16pt) than Volume 1 (10pt)
    //    and confirm preview matches apply's estimated_pages for Volume 2.
    let two_vols = vec![
        PhysicalSplitSpec {
            title: "Saga".into(),
            subtitle: Some("Vol 1".into()),
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2), NodeId(3)],
            include_toc: None,
            toc: None,
        },
        PhysicalSplitSpec {
            title: "Saga".into(),
            subtitle: Some("Vol 2".into()),
            author_line: None,
            node_ids: vec![NodeId(4), NodeId(5), NodeId(6)],
            include_toc: None,
            toc: None,
        },
    ];
    sess.set_physical_splits(two_vols.clone()).unwrap();
    sess.set_typography(
        2,
        TypographyPatch {
            font_size_pt: Some(16.0),
            leading_pt: Some(22.0),
            ..Default::default()
        },
    )
    .unwrap();
    let prev_diff_layout = sess
        .preview_physical_splits(two_vols.clone(), None)
        .unwrap();
    let apply_diff_layout = sess.set_physical_splits(two_vols).unwrap();
    assert_eq!(
        prev_diff_layout.volumes[0].estimated_pages, apply_diff_layout[0].estimated_pages,
        "Volume 1 preview must match apply"
    );
    assert_eq!(
        prev_diff_layout.volumes[1].estimated_pages, apply_diff_layout[1].estimated_pages,
        "Volume 2 preview must re-estimate using Volume 2's 16pt layout"
    );
    assert!(
        prev_diff_layout.volumes[1].estimated_pages > prev_diff_layout.volumes[0].estimated_pages,
        "Volume 2 at 16pt must estimate more pages than Volume 1 at 10pt"
    );

    // W1A-14: Split dry-runs enforce expected_state_version consistently.
    let stale_ver = sess.state_version().wrapping_add(99);
    let stale_exp = sess
        .execute(CoreCommand::SetPhysicalSplits(
            PhysicalSplitsCommand::Explicit {
                splits: vec![PhysicalSplitSpec {
                    title: "Saga".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(1), NodeId(2)],
                    include_toc: None,
                    toc: None,
                }],
                subtitle_pattern: None,
                dry_run: true,
                expected_state_version: Some(stale_ver),
            },
        ))
        .err()
        .expect("explicit dry-run with stale state_version must fail");
    assert_eq!(stale_exp.code(), ErrorCode::StalePreview);

    let stale_auto = sess
        .execute(CoreCommand::SetPhysicalSplits(
            PhysicalSplitsCommand::Auto {
                node_ids: None,
                target_pages: 300,
                title_prefix: None,
                subtitle_pattern: None,
                respect_containers: true,
                dry_run: true,
                expected_state_version: Some(stale_ver),
            },
        ))
        .err()
        .expect("auto dry-run with stale state_version must fail");
    assert_eq!(stale_auto.code(), ErrorCode::StalePreview);

    // W1A-07: page_kind: DividerPage rejects continued containers, and page_kind rejects
    // non-zero page_offset / out-of-range max_pages.
    let mut div_sess = common::make_session(make_flat_work(4, 120), true).unwrap();
    let shared_part = div_sess
        .group_literary(
            NodeKind::Part,
            "Shared Part".into(),
            &[NodeId(1), NodeId(2), NodeId(3), NodeId(4)],
        )
        .unwrap();
    div_sess
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Saga".into(),
                subtitle: Some("Book 1".into()),
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(2)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Saga".into(),
                subtitle: Some("Book 2".into()),
                author_line: None,
                node_ids: vec![NodeId(3), NodeId(4)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    let cont_err = div_sess
        .execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
            volume_id: 2,
            node_id: Some(shared_part),
            max_pages: 1,
            page_offset: 0,
            allow_unassigned: false,
            format: PreviewFormat::Svg,
            page_kind: Some(PreviewPageKind::DividerPage),
        }))
        .err()
        .expect("continued container in Volume 2 must not render a divider page");
    assert_eq!(cont_err.code(), ErrorCode::InvalidInput);

    let offset_err = div_sess
        .execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
            volume_id: 1,
            node_id: None,
            max_pages: 1,
            page_offset: 1,
            allow_unassigned: false,
            format: PreviewFormat::Svg,
            page_kind: Some(PreviewPageKind::TitlePage),
        }))
        .err()
        .expect("non-zero page_offset with page_kind must be rejected");
    assert_eq!(offset_err.code(), ErrorCode::InvalidInput);

    // W1A-06: respect_containers=true merges trailing units within 18% tolerance and routes
    // ungrouped runs through split_segment_balanced.
    // Flat ~300pp book (150 chapters x ~2pp each under Recto) at target 300pp -> 1 book (no runt).
    let mut flat_sess = common::make_session(make_flat_work(150, 260), false).unwrap();
    let flat_preview = flat_sess
        .preview_auto_splits(None, 300, None, Some("Book {n}"), true)
        .unwrap();
    assert_eq!(
        flat_preview.volumes.len(),
        1,
        "flat ~300pp book at target 300 with respect_containers=true must not produce a runt tail (got {:?})",
        flat_preview
            .volumes
            .iter()
            .map(|v| v.estimated_pages)
            .collect::<Vec<_>>()
    );

    // Container book: Part 1 (~280pp = 140 chapters) + Part 2 (~30pp = 15 chapters) at target 300pp
    // -> merges trailing Part 2 within 18% tolerance instead of producing a 30pp runt volume.
    let mut cont_sess = common::make_session(make_flat_work(155, 260), false).unwrap();
    let p1_ids: Vec<NodeId> = (1..=140).map(NodeId).collect();
    let p2_ids: Vec<NodeId> = (141..=155).map(NodeId).collect();
    cont_sess
        .group_literary(NodeKind::Part, "Part One".into(), &p1_ids)
        .unwrap();
    cont_sess
        .group_literary(NodeKind::Part, "Part Two".into(), &p2_ids)
        .unwrap();
    let cont_preview = cont_sess
        .preview_auto_splits(None, 300, None, Some("Book {n}"), true)
        .unwrap();
    assert_eq!(
        cont_preview.volumes.len(),
        1,
        "280pp + 30pp containers at target 300 must merge within 18% tolerance (got {:?})",
        cont_preview
            .volumes
            .iter()
            .map(|v| v.estimated_pages)
            .collect::<Vec<_>>()
    );
}
