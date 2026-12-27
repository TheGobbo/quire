use crate::common;

use quire_core::archive::export_project_archive;
use quire_core::command::CoreCommand;
use quire_core::error::SessionError;
use quire_core::model::{
    AssetStore, Block, DropCapStyle, ImageSpecPatch, Inline, LiteraryNode, NodeId, NodeKind,
    Project, Work, WorkMetadata,
};
use quire_core::session::{ImpositionPatch, MAX_COMPILE_WORDS, QuireSession, TypographyPatch};
use quire_core::structure::{PhysicalSplitSpec, SplitPoint};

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
            .update_node(vol1, None, Some(NodeKind::Chapter), None)
            .is_err(),
        "reclassifying a container with children to chapter must fail"
    );

    // An update that supplies no field is refused; one that matches the node's current state
    // succeeds without consuming an undo slot.
    let before_undo = session.undo_depth();
    let before_version = session.state_version();
    assert!(matches!(
        session.update_node(NodeId(5), None, None, None),
        Err(SessionError::InvalidInput(_))
    ));
    let current_title = session
        .project()
        .unwrap()
        .work()
        .unwrap()
        .find_node(NodeId(5))
        .unwrap()
        .title
        .clone();
    session
        .update_node(
            NodeId(5),
            Some(current_title),
            Some(NodeKind::Chapter),
            Some(false),
        )
        .unwrap();
    assert_eq!(session.undo_depth(), before_undo);
    assert_eq!(session.state_version(), before_version);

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
    let clear_ch_hooks: TypographyPatch = serde_json::from_str(
        r#"{"chapter_heading_font": null, "chapter_heading_ornament_asset": null}"#,
    )
    .unwrap();
    assert_eq!(clear_ch_hooks.chapter_heading_font, Some(None));
    assert_eq!(clear_ch_hooks.chapter_heading_ornament_asset, Some(None));
    let keep_ch_hooks: TypographyPatch = serde_json::from_str(r#"{}"#).unwrap();
    assert_eq!(keep_ch_hooks.chapter_heading_font, None);
    assert_eq!(keep_ch_hooks.chapter_heading_ornament_asset, None);

    // Chapter heading craft-hook validation, trimming, bounds, and layout_artwork_assets parity.
    {
        use quire_core::model::{AssetId, ChapterHeadingOrnamentPosition, LayoutSpec};
        let def = LayoutSpec::default();
        assert_eq!(def.chapter_heading_font, None);
        assert_eq!(def.chapter_heading_ornament_asset, None);
        assert_eq!(
            def.chapter_heading_ornament_position,
            ChapterHeadingOrnamentPosition::Below
        );
        assert_eq!(def.chapter_heading_ornament_height_mm, 8.0);

        let mut bad_font = LayoutSpec {
            chapter_heading_font: Some("Bad\0Font".into()),
            ..LayoutSpec::default()
        };
        assert!(bad_font.validate(None, None).is_err());
        bad_font.chapter_heading_font = Some("A".repeat(161));
        assert!(bad_font.validate(None, None).is_err());
        bad_font.chapter_heading_font = Some("A".repeat(160));
        assert!(bad_font.validate(None, None).is_ok());

        for bad_h in [2.99, 60.01, f64::NAN, f64::INFINITY] {
            let l = LayoutSpec {
                chapter_heading_ornament_height_mm: bad_h,
                ..LayoutSpec::default()
            };
            assert!(l.validate(None, None).is_err(), "height {bad_h} must fail");
        }
        let mut with_orn = LayoutSpec {
            chapter_heading_ornament_asset: Some(AssetId("missing-orn".into())),
            chapter_heading_ornament_position: ChapterHeadingOrnamentPosition::Above,
            chapter_heading_ornament_height_mm: 12.0,
            ..LayoutSpec::default()
        };
        assert!(
            with_orn
                .layout_artwork_assets()
                .contains(&&AssetId("missing-orn".into()))
        );
        let empty_store = AssetStore::default();
        assert!(
            with_orn
                .validate(Some(&empty_store), Some(&empty_store))
                .is_err()
        );
        let round_json = serde_json::to_string(&with_orn).unwrap();
        let round_parsed: LayoutSpec = serde_json::from_str(&round_json).unwrap();
        assert_eq!(round_parsed, with_orn);

        // Session patch trims font & asset and normalizes empty strings to None.
        let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><path d="M0 5 H20"/></svg>"#;
        session
            .add_custom_asset("ch-orn", "image/svg+xml", svg.to_vec())
            .unwrap();
        let set_view = session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_heading_font: Some(Some("  DejaVu Serif  ".into())),
                    chapter_heading_ornament_asset: Some(Some(AssetId("  ch-orn  ".into()))),
                    chapter_heading_ornament_position: Some(ChapterHeadingOrnamentPosition::Above),
                    chapter_heading_ornament_height_mm: Some(14.0),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(
            set_view.layout.chapter_heading_font.as_deref(),
            Some("DejaVu Serif")
        );
        assert_eq!(
            set_view.layout.chapter_heading_ornament_asset,
            Some(AssetId("ch-orn".into()))
        );
        assert_eq!(
            set_view.layout.chapter_heading_ornament_position,
            ChapterHeadingOrnamentPosition::Above
        );
        assert_eq!(set_view.layout.chapter_heading_ornament_height_mm, 14.0);

        let cleared_view = session
            .set_typography(
                1,
                TypographyPatch {
                    chapter_heading_font: Some(Some("   ".into())),
                    chapter_heading_ornament_asset: Some(Some(AssetId("   ".into()))),
                    chapter_heading_ornament_position: Some(ChapterHeadingOrnamentPosition::Below),
                    chapter_heading_ornament_height_mm: Some(8.0),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(cleared_view.layout.chapter_heading_font, None);
        assert_eq!(cleared_view.layout.chapter_heading_ornament_asset, None);
        with_orn.chapter_heading_ornament_asset = None;
        assert!(
            with_orn
                .validate(Some(&empty_store), Some(&empty_store))
                .is_ok()
        );
    }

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

    // A save always stamps this release, so the bad version is written into the manifest.
    let bad_ver = with_manifest_version(
        &export_project_archive(&Project::from_work(make_flat_work(2, 20))).unwrap(),
        "2099.01.01",
    );
    assert!(fresh.load_project_archive(&bad_ver).is_err());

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

/// The optional font fields share one contract: JSON `null` clears and an omitted key keeps,
/// validation rejects NUL and more than 160 characters, a session patch trims and turns a blank
/// name into `None`, and the archive and referenced-font list carry the value.
/// Stored layouts and patches written before the monospace rename keep working: the legacy
/// `code_font_family` key reads into `monospace_font` (presets are covered with the preset
/// round trip).
#[test]
fn legacy_code_font_family_reads_as_monospace_font() {
    use quire_core::model::LayoutSpec;
    let mut stored = serde_json::to_value(LayoutSpec::default()).unwrap();
    let obj = stored.as_object_mut().unwrap();
    obj.remove("monospace_font");
    obj.insert("code_font_family".into(), serde_json::json!("Fira Mono"));
    let layout: LayoutSpec = serde_json::from_value(stored).unwrap();
    assert_eq!(layout.monospace_font.as_deref(), Some("Fira Mono"));
    assert_eq!(layout.monospace_font(), Some("Fira Mono"));

    let set: TypographyPatch =
        serde_json::from_str(r#"{"code_font_family": "Fira Mono"}"#).unwrap();
    assert_eq!(set.monospace_font, Some(Some("Fira Mono".into())));
    let cleared: TypographyPatch = serde_json::from_str(r#"{"code_font_family": null}"#).unwrap();
    assert_eq!(cleared.monospace_font, Some(None));
}

#[test]
fn section_title_limits_survive_grouping_and_renaming() {
    use quire_core::error::RangeUnit;
    use quire_core::policy::MAX_TITLE_CHARS;

    let mut session = common::make_session(make_flat_work(2, 20), false).unwrap();
    let version = session.state_version();
    let title = "𐐀".repeat(MAX_TITLE_CHARS + 1);
    for error in [
        session
            .update_node(NodeId(1), Some(title.clone()), None, None)
            .unwrap_err(),
        session
            .group_literary(NodeKind::Part, title, &[NodeId(1)])
            .unwrap_err(),
    ] {
        let range = error.to_structured().range.unwrap();
        assert_eq!(range.field, "title");
        assert_eq!(range.unit, Some(RangeUnit::Characters));
        assert_eq!(range.max, MAX_TITLE_CHARS as f64);
        assert_eq!(range.got, (MAX_TITLE_CHARS + 1) as f64);
    }
    assert_eq!(session.state_version(), version);
}

#[test]
fn title_page_fields_report_the_same_character_bounds_on_preview_and_apply() {
    use quire_core::error::{RangeUnit, RangeViolation};
    use quire_core::model::bounds::{MAX_PAGE_SUBTITLE_CHARS, MAX_PAGE_TITLE_CHARS};

    let mut session = common::make_session(make_flat_work(1, 20), false).unwrap();
    for (field, min, max) in [
        ("volume title", 1, MAX_PAGE_TITLE_CHARS),
        ("volume subtitle", 0, MAX_PAGE_SUBTITLE_CHARS),
        ("volume author_line", 0, MAX_PAGE_TITLE_CHARS),
    ] {
        let patch = |text| {
            let mut patch = TypographyPatch::default();
            match field {
                "volume title" => patch.title = Some(text),
                "volume subtitle" => patch.subtitle = Some(Some(text)),
                _ => patch.author_line = Some(Some(text)),
            }
            patch
        };
        let valid = "𐐀".repeat(max);
        session
            .set_typography(1, patch(format!(" {valid} ")))
            .unwrap();
        let version = session.state_version();
        let over = patch(format!("{valid}A"));
        for error in [
            session
                .preview_typography_impact(1, over.clone(), None)
                .unwrap_err(),
            session.set_typography(1, over).unwrap_err(),
        ] {
            assert_eq!(
                error.to_structured().range,
                Some(RangeViolation {
                    field: field.into(),
                    min: min as f64,
                    max: max as f64,
                    got: (max + 1) as f64,
                    unit: Some(RangeUnit::Characters),
                })
            );
        }
        assert!(
            session
                .set_typography(1, patch("two\nlines".into()))
                .is_err()
        );
        assert_eq!(session.state_version(), version);
    }
}

#[test]
fn optional_layout_fonts_share_patch_validation_and_reference_contracts() {
    use quire_core::model::LayoutSpec;
    type LayoutField = fn(&mut LayoutSpec) -> &mut Option<String>;
    type PatchField = fn(&mut TypographyPatch) -> &mut Option<Option<String>>;
    let fields: [(&str, LayoutField, PatchField); 2] = [
        (
            "chapter_heading_font",
            |l| &mut l.chapter_heading_font,
            |p| &mut p.chapter_heading_font,
        ),
        (
            "monospace_font",
            |l| &mut l.monospace_font,
            |p| &mut p.monospace_font,
        ),
    ];
    for (name, layout_field, patch_field) in fields {
        let mut cleared: TypographyPatch =
            serde_json::from_str(&format!(r#"{{"{name}": null}}"#)).unwrap();
        assert_eq!(*patch_field(&mut cleared), Some(None), "{name}");
        let mut kept: TypographyPatch = serde_json::from_str("{}").unwrap();
        assert_eq!(*patch_field(&mut kept), None, "{name}");

        let mut layout = LayoutSpec::default();
        assert_eq!(*layout_field(&mut layout), None, "{name}");
        for (value, ok) in [
            ("Bad\0Font".to_string(), false),
            ("A".repeat(161), false),
            ("A".repeat(160), true),
        ] {
            *layout_field(&mut layout) = Some(value);
            assert_eq!(layout.validate(None, None).is_ok(), ok, "{name}");
        }

        let mut session = common::make_session(make_flat_work(1, 20), false).unwrap();
        let mut set = TypographyPatch::default();
        *patch_field(&mut set) = Some(Some("  Fira Mono  ".into()));
        let mut view = session.set_typography(1, set).unwrap();
        assert_eq!(
            layout_field(&mut view.layout).as_deref(),
            Some("Fira Mono"),
            "{name}"
        );
        let project = session.project().unwrap();
        assert!(
            project.referenced_font_families().contains("fira mono"),
            "{name} is a referenced font family"
        );
        let archive = export_project_archive(project).unwrap();
        let mut reloaded = quire_core::archive::import_project_archive(&archive).unwrap();
        assert_eq!(
            layout_field(&mut reloaded.volumes[0].layout).as_deref(),
            Some("Fira Mono"),
            "{name}"
        );
        let mut blank = TypographyPatch::default();
        *patch_field(&mut blank) = Some(Some("   ".into()));
        let mut view = session.set_typography(1, blank).unwrap();
        assert_eq!(*layout_field(&mut view.layout), None, "{name}");
    }
}

/// A preformatted block costs at least one estimated line per source line, blank lines included,
/// so a long listing never estimates shorter than the same number of one-word paragraphs.
#[test]
fn preformatted_page_estimate_counts_every_source_line() {
    use quire_core::model::LayoutSpec;
    use quire_core::structure::estimate_node_raw_pages;
    let layout = LayoutSpec::default();
    let node = |blocks: Vec<Block>| LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: "C".into(),
        blocks,
        children: Vec::new(),
    };
    for n in [1usize, 2, 10, 80, 400] {
        // Every third line blank; the last line never is, so no line is trimmed.
        let lines: Vec<String> = (0..n)
            .map(|i| {
                if i % 3 == 1 && i + 1 < n {
                    String::new()
                } else {
                    "x".into()
                }
            })
            .collect();
        let code = node(vec![Block::Preformatted {
            content: quire_core::model::preformatted_inlines(&lines),
            language: None,
        }]);
        let paragraphs = node(
            (0..n)
                .map(|_| Block::paragraph(vec![Inline::Text("x".into())]))
                .collect(),
        );
        assert!(
            estimate_node_raw_pages(&code, &layout)
                >= estimate_node_raw_pages(&paragraphs, &layout),
            "{n} lines"
        );
    }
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

    // 4) auto_split_volumes(respect_containers: true) warns explicitly when an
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
    let diag = sess.compile_and_inspect(1).unwrap();
    let imp = sess.impose_volume(1).unwrap();
    assert!(diag.warnings.iter().any(|w| w.contains("duplicate page")));
    assert!(imp.warnings.iter().any(|w| w.contains("duplicate page")));
    for warnings in [
        &updated.structured_warnings,
        &diag.structured_warnings,
        &imp.structured_warnings,
    ] {
        assert!(
            warnings.iter().any(|w| matches!(
                w.detail,
                Some(
                    quire_core::diagnostics::WarningDetail::CustomSignaturesExtra {
                        requested_sheets: 8,
                        needed_sheets: 2,
                        extra_sheets: 6,
                        extra_blank_pages: 24,
                    }
                )
            )),
            "expected the same extra sheets and blank pages in all stages: {warnings:?}"
        );
    }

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

    // 4) Pre-compile table-cell guard rejects a 64x1000 table fast (before Typst runs)
    //    while a normal 100x5 book table compiles cleanly.
    let giant_headers: Vec<Vec<Inline>> = (0..64)
        .map(|c| vec![Inline::Text(format!("C{c}"))])
        .collect();
    let giant_rows: Vec<Vec<Vec<Inline>>> = (0..1_000)
        .map(|r| {
            (0..64)
                .map(|c| vec![Inline::Text(format!("{r}:{c}"))])
                .collect()
        })
        .collect();
    let giant_table_work = Work {
        metadata: WorkMetadata {
            title: "Giant Table Probe".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Matrix".into(),
            blocks: vec![Block::Table {
                headers: giant_headers,
                rows: giant_rows,
            }],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    if let Some(mut giant_sess) = common::make_session(giant_table_work, true) {
        let started = std::time::Instant::now();
        let table_err = giant_sess
            .compile_and_inspect(1)
            .expect_err("64x1000 table must fail pre-compile table-cell guard");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "table-cell guard must reject in milliseconds, took {:?}",
            started.elapsed()
        );
        assert!(
            matches!(
                table_err,
                SessionError::VolumeTablesTooLarge {
                    volume_id: 1,
                    table_cells: 64_064,
                    max_table_cells: 4_000,
                    ..
                }
            ),
            "expected VolumeTablesTooLarge, got {table_err:?}"
        );
        let structured = table_err.to_structured();
        assert_eq!(
            structured.code,
            quire_core::error::ErrorCode::VolumeTooLarge
        );
        let oversize = structured
            .oversize
            .expect("VolumeTablesTooLarge must populate structured oversize details");
        assert_eq!(oversize.volume_id, 1);
        assert_eq!(oversize.table_cells, Some(64_064));
        assert_eq!(oversize.max_table_cells, Some(4_000));
        assert!(oversize.max_words > 0 && oversize.max_pages > 0);
    }

    // 200 small 7x10 tables (14,000 total cells, max single table = 70) must pass the
    // table-cell guard cleanly without lifting caps.
    let small_headers: Vec<Vec<Inline>> = (0..7)
        .map(|c| vec![Inline::Text(format!("H{c}"))])
        .collect();
    let small_rows: Vec<Vec<Vec<Inline>>> = (0..9)
        .map(|r| {
            (0..7)
                .map(|c| vec![Inline::Text(format!("{r}.{c}"))])
                .collect()
        })
        .collect();
    let many_small_tables_work = Work {
        metadata: WorkMetadata {
            title: "200 Recipe Tables".into(),
            ..Default::default()
        },
        tree: (1u32..=200)
            .map(|id| LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: format!("Recipe {id}"),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Intro.".into())]),
                    Block::Table {
                        headers: small_headers.clone(),
                        rows: small_rows.clone(),
                    },
                ],
                children: Vec::new(),
            })
            .collect(),
        ..Default::default()
    };
    let proj_many = Project::from_work(many_small_tables_work);
    let (total_cells, max_single) = quire_core::structure::count_volume_table_cells(
        proj_many.work().unwrap(),
        &proj_many.volumes[0],
    );
    assert_eq!((total_cells, max_single), (14_000, 70));
    assert!(total_cells <= quire_core::typeset::MAX_COMPILE_TABLE_CELLS);
    assert!(max_single <= quire_core::typeset::MAX_SINGLE_TABLE_CELLS);

    let normal_headers: Vec<Vec<Inline>> = (0..5)
        .map(|c| vec![Inline::Text(format!("Col {c}"))])
        .collect();
    let normal_rows: Vec<Vec<Vec<Inline>>> = (0..100)
        .map(|r| {
            (0..5)
                .map(|c| vec![Inline::Text(format!("v{r}-{c}"))])
                .collect()
        })
        .collect();
    let normal_table_work = Work {
        metadata: WorkMetadata {
            title: "Normal Book Table".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Appendix".into(),
            blocks: vec![Block::Table {
                headers: normal_headers,
                rows: normal_rows,
            }],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    if let Some(mut normal_sess) = common::make_session(normal_table_work, true) {
        let diag = normal_sess
            .compile_and_inspect(1)
            .expect("100x5 (505-cell) book table must compile normally");
        assert!(diag.total_pages >= 1);
    }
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
fn block_writes_reject_shifted_indices_without_changing_the_manuscript_or_history() {
    use quire_core::command::{CoreOutput, EditTextCommand};
    use quire_core::edit::BlockAlignPatch;

    let mut work = make_flat_work(1, 1);
    work.tree[0].blocks = ["first", "second", "third", "fourth"]
        .map(|s| Block::paragraph(vec![Inline::Text(s.into())]))
        .into();
    let mut session = common::make_session(work, false).unwrap();
    let node_id = NodeId(1);
    let read = |s: &QuireSession| s.read_chapter(node_id, 0, 4).unwrap();
    let version = read(&session).state_version.unwrap();
    assert_eq!(version, session.state_version());
    session.delete_blocks(node_id, &[0]).unwrap();
    let shifted = read(&session);
    let current = shifted.state_version.unwrap();
    assert_ne!(version, current);
    let history = (session.undo_depth(), session.redo_depth());
    let edit = |new_text, align, expected_state_version| EditTextCommand::EditBlock {
        node_id,
        block_index: 1,
        new_text,
        format: None,
        align,
        expected_state_version,
    };
    for cmd in [
        edit(Some("wrong target".into()), None, Some(version)),
        edit(None, Some(BlockAlignPatch::Right), Some(version)),
        EditTextCommand::DeleteBlocks {
            node_id,
            block_indices: vec![0, 1],
            expected_state_version: Some(version),
        },
    ] {
        assert!(matches!(
            session.execute(CoreCommand::EditText(cmd)),
            Err(SessionError::StalePreview { expected, actual }) if expected == version && actual == current
        ));
        assert_eq!(
            serde_json::to_value(read(&session)).unwrap(),
            serde_json::to_value(&shifted).unwrap()
        );
        assert_eq!((session.undo_depth(), session.redo_depth()), history);
    }

    let corrected = edit(
        Some("new third".into()),
        Some(BlockAlignPatch::Center),
        Some(current),
    );
    assert!(matches!(
        session.execute(CoreCommand::EditText(corrected)),
        Ok(CoreOutput::BlockEdited(result))
            if result.changed && result.state_version == Some(session.state_version())
    ));
    let reread = session.read_chapter(node_id, 1, 1).unwrap();
    assert_eq!(reread.blocks[0].text, "new third");
    assert_ne!(reread.state_version, Some(current));
    assert!(matches!(
        session.execute(CoreCommand::EditText(EditTextCommand::DeleteBlocks {
            node_id,
            block_indices: vec![0, 2],
            expected_state_version: reread.state_version,
        })),
        Ok(CoreOutput::BlocksDeleted { deleted: 2, .. })
    ));
    let remaining = read(&session);
    assert_eq!(remaining.total_blocks, 1);
    assert_eq!(remaining.blocks[0].text, "new third");
}

#[test]
fn edit_block_command_rejects_format_without_text_and_an_empty_edit() {
    let mut session = common::make_session(make_flat_work(1, 50), false).unwrap();
    let depth = session.undo_depth();
    for (raw, needle) in [
        (
            r#"{"edit_text":{"edit_block":{"node_id":1,"block_index":0,"format":"markup","align":"center"}}}"#,
            "'format' requires 'new_text'",
        ),
        (
            r#"{"edit_text":{"edit_block":{"node_id":1,"block_index":0}}}"#,
            "'new_text' or 'align'",
        ),
    ] {
        let cmd: CoreCommand = serde_json::from_str(raw).unwrap();
        match session.execute(cmd) {
            Err(SessionError::InvalidInput(msg)) => assert!(msg.contains(needle), "{msg}"),
            Err(other) => panic!("{raw}: expected invalid input, got {other:?}"),
            Ok(_) => panic!("{raw}: expected invalid input"),
        }
    }
    assert_eq!(session.undo_depth(), depth);
}

#[test]
fn node_exclusion_set_is_idempotent_and_combined_update_is_one_undo_step() {
    let mut session = common::make_session(make_flat_work(3, 50), false).unwrap();
    let printed = |session: &QuireSession| -> Vec<NodeId> {
        session
            .project()
            .unwrap()
            .volumes
            .iter()
            .flat_map(|v| v.node_ids.iter().copied())
            .collect()
    };
    let depth = session.undo_depth();
    session
        .update_node(NodeId(2), None, None, Some(false))
        .unwrap();
    assert_eq!(
        session.undo_depth(),
        depth,
        "including an included node is a no-op"
    );

    session
        .update_node(NodeId(2), Some("Renamed".into()), None, Some(true))
        .unwrap();
    assert_eq!(
        session.undo_depth(),
        depth + 1,
        "one step for title and exclusion"
    );
    assert_eq!(printed(&session), vec![NodeId(1), NodeId(3)]);
    session
        .update_node(NodeId(2), None, None, Some(true))
        .unwrap();
    assert_eq!(
        session.undo_depth(),
        depth + 1,
        "excluding an excluded node is a no-op"
    );

    assert_eq!(session.undo().unwrap().reverted_action, "update_node");
    assert_eq!(printed(&session), vec![NodeId(1), NodeId(2), NodeId(3)]);
    let title = session.inspect_structure(0, 10).unwrap().tree[1]
        .title
        .clone();
    assert_eq!(
        title, "Chapter 2",
        "undo reverts title and exclusion together"
    );

    session
        .update_node(NodeId(1), None, None, Some(true))
        .unwrap();
    session
        .update_node(NodeId(3), None, None, Some(true))
        .unwrap();
    let version = session.state_version();
    let depth = session.undo_depth();
    let err = session
        .update_node(NodeId(2), Some("Renamed".into()), None, Some(true))
        .expect_err("excluding the only printed chapter rejects the whole update");
    assert!(err.to_string().contains("only printed chapter"));
    assert_eq!(printed(&session), vec![NodeId(2)]);
    let title = session.inspect_structure(0, 10).unwrap().tree[1]
        .title
        .clone();
    assert_eq!(
        title, "Chapter 2",
        "a rejected update leaves the title unchanged"
    );
    assert_eq!(session.state_version(), version);
    assert_eq!(session.undo_depth(), depth);
    assert_eq!(
        session.undo().unwrap().reverted_action,
        "set_node_excluded",
        "an exclusion-only update keeps its own history label"
    );
}

mod exclusion_restoration {
    use super::{
        Block, Inline, NodeId, PhysicalSplitSpec, QuireSession, SplitPoint, TypographyPatch,
        common, make_flat_work,
    };
    use quire_core::session::ChapterOverridePatch;

    fn books(groups: &[&[u32]]) -> Vec<PhysicalSplitSpec> {
        groups
            .iter()
            .enumerate()
            .map(|(i, ids)| PhysicalSplitSpec {
                title: format!("Binding {i}"),
                subtitle: None,
                author_line: None,
                node_ids: ids.iter().copied().map(NodeId).collect(),
                include_toc: None,
                toc: None,
            })
            .collect()
    }

    fn set_excluded(session: &mut QuireSession, chapter: u32, excluded: bool) {
        session
            .update_node(NodeId(chapter), None, None, Some(excluded))
            .unwrap();
    }

    fn reopen(session: &mut QuireSession) {
        let bytes = session.export_project_archive().unwrap();
        session.load_project_archive(&bytes).unwrap();
    }

    #[test]
    fn physical_words_follow_assigned_blocks_across_nested_splits() {
        use quire_core::diagnostics::WarningDetail;
        use quire_core::model::NodeKind;

        let mut work = make_flat_work(4, 5);
        let mut inner = work.tree.remove(1);
        inner.kind = NodeKind::Part;
        inner.children = work.tree.split_off(1);
        inner.children[1].blocks =
            vec![Block::paragraph(vec![Inline::Text("long ".repeat(30_000))])];
        work.tree[0].kind = NodeKind::Volume;
        work.tree[0].children.push(inner);

        let mut session = common::make_session(work, false).unwrap();
        session.set_max_compile_pages_override(Some(32));
        let (limit, _) = session.effective_compile_limits_info();
        for specs in [
            books(&[&[1, 2, 3, 4]]),
            books(&[&[1], &[2, 3, 4]]),
            books(&[&[1, 2], &[3, 4]]),
            books(&[&[1, 2, 3]]),
        ] {
            let preview = session
                .preview_physical_splits(specs.clone(), None)
                .unwrap();
            let applied = session.set_physical_splits(specs).unwrap();
            reopen(&mut session);
            let report = session.inspect_structure(0, 1).unwrap();
            assert_eq!(report.total_words, 30_015);
            assert_eq!(report.tree[0].word_count, report.total_words);
            assert_eq!(report.tree[0].children[0].word_count, 30_010);

            let nodes = session.project().unwrap().work().unwrap().node_map();
            for (i, volume) in report.volumes.iter().enumerate() {
                let words: usize = volume
                    .node_ids
                    .iter()
                    .flat_map(|id| &nodes[id].blocks)
                    .map(Block::word_count)
                    .sum();
                for estimate in [&preview.volumes[i], &applied[i], volume] {
                    assert_eq!(estimate.word_count, words, "{:?}", volume.node_ids);
                }
                let warning =
                    preview.volumes[i]
                        .structured_warnings
                        .iter()
                        .find_map(|w| match w.detail {
                            Some(WarningDetail::SplitCompileLimitExceeded { words, .. }) => {
                                Some(words)
                            }
                            _ => None,
                        });
                assert_eq!(warning, (words > limit).then_some(words));
            }
        }
        for node in session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
        {
            let view = session.read_chapter(node.id, 0, 1).unwrap();
            assert_eq!(
                view.word_count,
                node.blocks.iter().map(Block::word_count).sum::<usize>()
            );
        }
    }

    #[test]
    fn physical_words_of_descendants_do_not_force_a_sliced_parent_preview() {
        use quire_core::model::NodeKind;
        use quire_core::typeset::PreviewFormat;

        let mut work = make_flat_work(2, 30_000);
        let child = work.tree.pop().unwrap();
        work.tree[0].kind = NodeKind::Book;
        work.tree[0].blocks = vec![Block::paragraph(vec![Inline::Text("Opening.".into())])];
        work.tree[0].children.push(child);
        let mut session = common::make_session(work, true).unwrap();
        let preview = session
            .preview_chapter(1, Some(NodeId(1)), 2, PreviewFormat::Svg)
            .unwrap();
        assert!(!preview.total_pages_estimated);
        assert!(!preview.truncated);
    }

    #[test]
    fn split_previews_count_dividers_from_the_first_included_leaf() {
        use quire_core::diagnostics::WarningDetail;
        use quire_core::model::NodeKind;

        let mut work = make_flat_work(6, 5);
        let mut second = work.tree.remove(3);
        second.children = work.tree.split_off(3);
        let mut first = work.tree.remove(1);
        first.children = work.tree.split_off(1);
        for part in [&mut first, &mut second] {
            part.kind = NodeKind::Part;
            part.title = "Interlude".into();
        }
        work.tree[0].kind = NodeKind::Volume;
        work.tree[0].children = vec![first, second];

        let mut session = common::make_session(work, false).unwrap();
        for specs in [
            books(&[&[1], &[2], &[3], &[4], &[5, 6]]),
            books(&[&[2], &[3], &[5], &[6]]),
            books(&[&[1, 2], &[3, 5], &[6]]),
            books(&[&[3], &[4, 5], &[6]]),
        ] {
            let applied = session.set_physical_splits(specs.clone()).unwrap();
            session.undo().unwrap();
            let limit = applied.iter().map(|v| v.estimated_pages).min().unwrap();
            for cap in [limit, limit - 1] {
                session.set_max_compile_pages_override(Some(cap));
                let preview = session
                    .preview_physical_splits(specs.clone(), None)
                    .unwrap();
                assert_eq!(preview.volumes.len(), applied.len());
                for (draft, book) in preview.volumes.iter().zip(&applied) {
                    assert_eq!(draft.node_ids, book.node_ids);
                    assert_eq!(
                        draft.estimated_pages, book.estimated_pages,
                        "{:?}",
                        book.node_ids
                    );
                    assert_eq!(
                        draft.estimated_signature_plan,
                        book.estimated_signature_plan
                    );
                    let warned = draft.structured_warnings.iter().any(|w| {
                        matches!(
                            w.detail,
                            Some(WarningDetail::SplitCompileLimitExceeded { .. })
                        )
                    });
                    assert_eq!(warned, book.estimated_pages > cap);
                }
            }
        }
    }

    #[test]
    fn flat_work_has_an_empty_continuation_set_for_each_book_id() {
        let mut session = common::make_session(make_flat_work(4, 5), false).unwrap();
        session
            .set_physical_splits(books(&[&[1, 2], &[3, 4]]))
            .unwrap();
        let mut project = session.project().unwrap().clone();
        project.volumes[0].id = 7;
        let continued = project.containers_continued_all();
        assert_eq!(continued.len(), project.volumes.len());
        for book in &project.volumes {
            assert!(continued[&book.id].is_empty());
        }
    }

    #[test]
    fn restored_openers_follow_book_order_independent_of_archive_ids() {
        let mut session = common::make_session(make_flat_work(6, 8), false).unwrap();
        session
            .set_physical_splits(books(&[&[1, 2], &[3, 4], &[5, 6]]))
            .unwrap();
        let mut project = session.project().unwrap().clone();
        for (vol, id) in project.volumes.iter_mut().zip([7, 1, 4]) {
            vol.id = id;
        }
        let bytes = super::export_project_archive(&project).unwrap();
        session.load_project_archive(&bytes).unwrap();
        set_excluded(&mut session, 3, true);
        set_excluded(&mut session, 5, true);
        reopen(&mut session);
        let report = session.inspect_structure(0, 1).unwrap();
        assert_eq!(report.excluded_openers.get(&1), Some(&NodeId(3)));
        assert_eq!(report.excluded_openers.get(&4), Some(&NodeId(5)));
        set_excluded(&mut session, 3, false);
        set_excluded(&mut session, 5, false);
        assert_eq!(session.project().unwrap().volumes, project.volumes);
    }

    #[test]
    fn excluded_count_tracks_whole_work_across_tree_windows_and_history() {
        let mut session = common::make_session(make_flat_work(8, 8), false).unwrap();
        session
            .set_physical_splits(books(&[&[1, 2, 4], &[5, 6, 7]]))
            .unwrap();
        let check = |session: &QuireSession, expected| {
            for (offset, limit) in [(0, 0), (0, 1), (3, 3), (0, 8)] {
                let report = session.inspect_structure(offset, limit).unwrap();
                assert_eq!(report.excluded_node_count, expected);
            }
        };
        check(&session, 2);
        set_excluded(&mut session, 5, true);
        check(&session, 3);
        session.undo().unwrap();
        check(&session, 2);
        session.redo().unwrap();
        reopen(&mut session);
        check(&session, 3);
    }

    #[test]
    fn bulk_exclusion_and_restoration_are_atomic_across_books() {
        let mut session = common::make_session(make_flat_work(6, 8), false).unwrap();
        session
            .set_physical_splits(books(&[&[1, 2, 3], &[4, 5, 6]]))
            .unwrap();
        let original = session.project().unwrap().volumes.clone();
        let depth = session.undo_depth();
        let ids = vec![NodeId(5), NodeId(4), NodeId(2), NodeId(4)];
        let err = session
            .set_nodes_excluded(vec![NodeId(1), NodeId(4), NodeId(5), NodeId(6)], true, None)
            .unwrap_err();
        assert_eq!(
            err.to_structured().reason,
            Some(quire_core::error::ErrorReason::WouldEmptyBook)
        );
        assert_eq!(session.project().unwrap().volumes, original);
        assert_eq!(session.undo_depth(), depth);
        let version = session.state_version();
        assert_eq!(
            session
                .set_nodes_excluded(ids.clone(), true, Some(version))
                .unwrap(),
            3
        );
        assert!(matches!(
            session.set_nodes_excluded(ids.clone(), false, Some(version)),
            Err(quire_core::error::SessionError::StalePreview { .. })
        ));
        let partial = session.project().unwrap().volumes.clone();
        assert_eq!(partial[0].node_ids, [NodeId(1), NodeId(3)]);
        assert_eq!(partial[1].node_ids, [NodeId(6)]);
        assert_eq!(
            session.set_nodes_excluded(ids.clone(), true, None).unwrap(),
            0
        );
        assert_eq!(session.undo_depth(), depth + 1);
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, original);
        session.redo().unwrap();
        assert_eq!(session.project().unwrap().volumes, partial);
        assert_eq!(session.set_nodes_excluded(ids, false, None).unwrap(), 3);
        assert_eq!(session.project().unwrap().volumes, original);
        session.undo().unwrap();
        assert_eq!(session.project().unwrap().volumes, partial);
    }

    #[test]
    fn excluding_the_last_chapter_preserves_each_book_and_its_history() {
        use quire_core::error::{ErrorCode, ErrorReason};
        use quire_core::model::NodeKind;
        use quire_core::session::ImpositionPatch;

        for book in 1..=3 {
            let mut session = common::make_session(make_flat_work(6, 8), false).unwrap();
            session
                .set_physical_splits(books(&[&[1, 2], &[3, 4], &[5, 6]]))
                .unwrap();
            session
                .set_imposition(
                    book,
                    ImpositionPatch {
                        page_range: Some(Some("1".into())),
                        custom_signatures: Some(Some(vec![2])),
                        ..Default::default()
                    },
                )
                .unwrap();
            let original = session.project().unwrap().volumes.clone();
            let last = NodeId(2 * book);
            let sibling = last.0 - 1;
            set_excluded(&mut session, sibling, true);
            let partial = session.project().unwrap().volumes.clone();
            set_excluded(&mut session, sibling, false);
            session.undo().unwrap();
            let version = session.state_version();
            let history = (session.undo_depth(), session.redo_depth());

            for combined in [false, true] {
                let error = session
                    .update_node(
                        last,
                        combined.then(|| "New title".into()),
                        combined.then_some(NodeKind::FrontMatter),
                        Some(true),
                    )
                    .unwrap_err()
                    .to_structured();
                assert_eq!(error.code, ErrorCode::InvalidInput);
                assert_eq!(error.reason, Some(ErrorReason::WouldEmptyBook));
                let project = session.project().unwrap();
                assert_eq!(project.volumes, partial);
                let chapter = project.work().unwrap().find_node(last).unwrap();
                assert_eq!(chapter.title, format!("Chapter {}", last.0));
                assert_eq!(chapter.kind, NodeKind::Chapter);
                assert_eq!(session.state_version(), version);
                assert_eq!((session.undo_depth(), session.redo_depth()), history);
            }

            session.redo().unwrap();
            assert_eq!(session.project().unwrap().volumes, original);
            session.undo().unwrap();
            reopen(&mut session);
            assert_eq!(session.project().unwrap().volumes, partial);
            set_excluded(&mut session, sibling, false);
            assert_eq!(session.project().unwrap().volumes, original);
        }
    }

    #[test]
    fn adjacent_exclusions_restore_the_original_books_and_overrides_in_any_order() {
        for boundary in [4, 8] {
            for reverse in [false, true] {
                let mut session = common::make_session(make_flat_work(12, 8), false).unwrap();
                session
                    .set_physical_splits(books(&[&[1, 2, 3, 4], &[5, 6, 7, 8], &[9, 10, 11, 12]]))
                    .unwrap();
                let mut patch = TypographyPatch::default();
                patch.chapter_overrides.insert(
                    NodeId(boundary + 1),
                    Some(ChapterOverridePatch {
                        tracking_em: Some(0.08),
                        ..Default::default()
                    }),
                );
                session.set_typography(boundary / 4 + 1, patch).unwrap();
                let original = session.project().unwrap().volumes.clone();

                // Both sides of a split lose chapters, including consecutive openers.
                let mut removed = [boundary - 1, boundary, boundary + 1, boundary + 2];
                for id in removed {
                    set_excluded(&mut session, id, true);
                }
                let partial = session.project().unwrap().volumes.clone();
                session.undo().unwrap();
                session.redo().unwrap();
                if reverse {
                    reopen(&mut session);
                    removed.reverse();
                }
                let book = boundary / 4 + 1;
                for id in removed {
                    let report = session.inspect_structure(0, 1).unwrap();
                    let printed = &report.volumes[(book - 1) as usize].node_ids;
                    let expected = (printed[0].0 > boundary + 1).then_some(NodeId(boundary + 1));
                    assert_eq!(report.excluded_openers.get(&book).copied(), expected);
                    set_excluded(&mut session, id, false);
                }
                assert!(
                    session
                        .inspect_structure(0, 1)
                        .unwrap()
                        .excluded_openers
                        .is_empty()
                );
                assert_eq!(session.project().unwrap().volumes, original);
                for _ in removed {
                    session.undo().unwrap();
                }
                assert_eq!(session.project().unwrap().volumes, partial);
                for _ in removed {
                    session.redo().unwrap();
                }
                assert_eq!(session.project().unwrap().volumes, original);
            }
        }
    }

    #[test]
    fn restoration_follows_surviving_books_without_crossing_new_splits() {
        let mut session = common::make_session(make_flat_work(7, 8), false).unwrap();
        session
            .set_physical_splits(books(&[&[1], &[2, 3], &[4, 5, 6, 7]]))
            .unwrap();
        set_excluded(&mut session, 4, true);
        // Explicitly remove the first book, then mark its gap intentional.
        session
            .set_physical_splits(books(&[&[2, 3], &[5, 6, 7]]))
            .unwrap();
        set_excluded(&mut session, 1, true);
        reopen(&mut session);
        let report = session.inspect_structure(0, 0).unwrap();
        assert_eq!(report.excluded_openers.get(&2), Some(&NodeId(4)));
        set_excluded(&mut session, 4, false);
        assert_eq!(
            session.project().unwrap().volumes[1].node_ids,
            [4, 5, 6, 7].map(NodeId)
        );

        set_excluded(&mut session, 4, true);
        set_excluded(&mut session, 5, true);
        session
            .set_physical_splits(books(&[&[2, 3, 5], &[6, 7]]))
            .unwrap();
        reopen(&mut session);
        assert!(
            session
                .inspect_structure(0, 0)
                .unwrap()
                .excluded_openers
                .is_empty()
        );
        set_excluded(&mut session, 4, false);
        assert_eq!(
            session.project().unwrap().volumes[0].node_ids,
            [2, 3, 4, 5].map(NodeId)
        );
        assert_eq!(
            session.project().unwrap().volumes[1].node_ids,
            [6, 7].map(NodeId)
        );
    }

    #[test]
    fn excluded_heading_splits_and_merges_keep_their_book_after_reload() {
        let mut work = make_flat_work(5, 8);
        work.tree[2].blocks.extend([
            Block::heading(2, vec![Inline::Text("Second scene".into())]),
            Block::paragraph(vec![Inline::Text("Another paragraph.".into())]),
        ]);
        let mut session = common::make_session(work, false).unwrap();
        session
            .set_physical_splits(books(&[&[1, 2], &[3, 4, 5]]))
            .unwrap();
        set_excluded(&mut session, 3, true);
        let created = session
            .split_literary_at(&[SplitPoint::title(NodeId(3), 1)], None)
            .unwrap()
            .created_node_ids[0];
        reopen(&mut session);
        set_excluded(&mut session, created.0, false);
        assert_eq!(
            session.project().unwrap().volumes[1].node_ids,
            [created, NodeId(4), NodeId(5)]
        );
        session.undo().unwrap();
        session.merge_literary_with_previous(created).unwrap();
        reopen(&mut session);
        set_excluded(&mut session, 3, false);
        assert_eq!(
            session.project().unwrap().volumes[1].node_ids,
            [3, 4, 5].map(NodeId)
        );
    }
}

#[test]
fn auto_split_without_node_ids_keeps_manual_chapter_exclusions() {
    let mut session = common::make_session(make_flat_work(8, 4000), false).unwrap();
    session
        .update_node(NodeId(3), None, None, Some(true))
        .unwrap();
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
    use quire_core::diagnostics::{StructuredWarning, WarningDetail};

    let Some(mut sess) = common::make_session(make_flat_work(6, 400), true) else {
        return;
    };
    let compiled = sess.compile_and_inspect(1).unwrap();
    assert!(compiled.total_pages >= 4, "fixture must span several pages");
    let has_short_schedule = |warnings: &[StructuredWarning]| {
        warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::CustomSignaturesShort { .. })))
    };
    let has_duplicate = |warnings: &[StructuredWarning]| {
        warnings
            .iter()
            .any(|w| matches!(w.detail, Some(WarningDetail::PageRangeDuplicates { .. })))
    };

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
        .compiled_structured_warnings
        .expect("a compiled volume reports its compiled warnings");
    assert!(has_short_schedule(&warnings), "{warnings:?}");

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
    let warnings = dup.compiled_structured_warnings.unwrap();
    assert!(!has_short_schedule(&warnings), "{warnings:?}");
    assert!(has_duplicate(&warnings), "{warnings:?}");

    let fixed = sess
        .set_imposition(
            1,
            ImpositionPatch {
                page_range: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let warnings = fixed.compiled_structured_warnings.unwrap();
    assert!(!has_duplicate(&warnings), "{warnings:?}");
    // The view matches what a fresh compile reports for the same settings.
    let fresh = sess.compile_and_inspect(1).unwrap();
    assert_eq!(warnings, fresh.structured_warnings);
    assert_eq!(fixed.compiled_warnings.unwrap(), fresh.warnings);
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
    assert_compact(
        layout.validate(None, None).unwrap_err().to_string(),
        "1e308",
    );

    let layout_nan = LayoutSpec {
        font_size_pt: f64::NAN,
        ..Default::default()
    };
    assert_compact(
        layout_nan.validate(None, None).unwrap_err().to_string(),
        "NaN",
    );

    let layout_inf = LayoutSpec {
        margin_inner_mm: f64::NEG_INFINITY,
        ..Default::default()
    };
    assert_compact(
        layout_inf.validate(None, None).unwrap_err().to_string(),
        "-inf",
    );

    let img = ImageSpec {
        width_percent: 1e308,
        ..Default::default()
    };
    assert_compact(img.validate().unwrap_err().to_string(), "1e308");

    let img_contrast = ImageSpec {
        contrast: 1e-6,
        ..Default::default()
    };
    assert_compact(img_contrast.validate().unwrap_err().to_string(), "1e-6");

    let imp = ImpositionSpec {
        sheet_width_mm: 1e308,
        ..Default::default()
    };
    assert_compact(imp.validate().unwrap_err().to_string(), "1e308");

    let mut imp_sm = ImpositionSpec::default();
    imp_sm.sewing_marks.margin_mm = 1e308;
    assert_compact(imp_sm.validate().unwrap_err().to_string(), "1e308");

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
    //    group_literary_nodes, set_physical_splits, and node exclusion without O(V*N)/O(M*N).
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

    session
        .update_node(NodeId(1500), None, None, Some(true))
        .unwrap();
    session
        .update_node(NodeId(1500), None, None, Some(false))
        .unwrap();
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
        .update_node(NodeId(1), None, Some(NodeKind::Part), None)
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
    use quire_core::testkit::run_seeded;

    let kinds = [
        NodeKind::Part,
        NodeKind::Volume,
        NodeKind::Book,
        NodeKind::Chapter,
        NodeKind::FrontMatter,
        NodeKind::BackMatter,
    ];

    run_seeded("structure_sequences", 1, |_seed, rng| {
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
            match rng.range(3) {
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
                        let start = rng.range(tree_ids.len());
                        let len = 1 + rng.range((tree_ids.len() - start).min(3));
                        let kind = *rng.choose(&kinds[..3]);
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
                    let target = *rng.choose(&all_ids);
                    let _ = session.ungroup_literary(target);
                }
                _ => {
                    // Attempt update (rename and/or reclassify) on any existing node.
                    let target = *rng.choose(&all_ids);
                    let kind = *rng.choose(&kinds);
                    let _ = session.update_node(target, Some(format!("N{step}")), Some(kind), None);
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
    });
}

#[test]
fn contract_bounds_stale_preview_splits_images_and_special_pages() {
    use quire_core::command::{
        CoreCommand, CoreOutput, EditTextCommand, NudgeTrailingPagesArgs, PhysicalSplitsCommand,
        PreviewChapterArgs, ReplaceTextArgs, SmartTypographyArgs,
    };
    use quire_core::edit::{ReplaceOptions, SampleWindow, SmartTypographyOptions};
    use quire_core::error::ErrorCode;
    use quire_core::images::{DPI_LOW_THRESHOLD, DPI_OK_THRESHOLD, ImageHeldBy};
    use quire_core::model::ContractBounds;
    use quire_core::typeset::{PreviewFormat, PreviewPageKind};

    // 1. ContractBounds and resolved layout metadata on StructureReport and VolumeSettingsView.
    let mut work = make_flat_work(6, 120);
    // Add an image in Chapter 1 so image limits, export_name, and intrinsic dims caching are exercised too.
    let png = common::make_png(100, 100);
    let img_id = work
        .assets
        .insert("OEBPS/images/fig1.png", "image/png", png);
    work.tree[0].blocks.push(Block::Image {
        asset_id: img_id.clone(),
        alt: "Figure".into(),
        caption: Some("Caption".into()),
    });
    // Add a short FrontMatter preface before two identical-titled Parts to exercise container ID grouping and packing.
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
    // NodeSummary carries opening_letter from core.
    assert_eq!(st.tree[0].opening_letter.as_deref(), Some("A"));

    // VolumeSettingsView exposes effective_chapter_break_space_mm (floored to 2.0) and title_page_lines.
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

    // inspect_images populates limits, export_name, and caches intrinsic dims.
    let imgs = session.inspect_images(1).unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].export_name.as_deref(), Some("fig1.png"));
    let lim = imgs[0].limits.as_ref().expect("image limits present");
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
        "intrinsic dims must be cached after first read"
    );

    // Compiled BookDiagnostics populates printed image warning pages and chapter opening letters.
    let diag = session.compile_and_inspect(1).unwrap();
    assert!(!diag.image_warnings.is_empty());
    assert!(
        diag.image_warnings[0].page.is_some(),
        "compiled image warning must carry printed page"
    );
    assert_eq!(
        diag.chapters
            .iter()
            .find(|c| c.node_id == NodeId(100))
            .and_then(|c| c.opening_letter.as_deref()),
        Some("A")
    );

    // Unified nudge range rejects values > 1.2 pt or > 0.025 em instead of silently clamping.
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
                added_page_id: None,
            }))
            .expect("special page preview succeeds");
        let CoreOutput::ChapterPreview(prev) = out else {
            panic!("expected ChapterPreview");
        };
        assert_eq!(prev.rendered_pages, 1);
        assert_eq!(prev.svgs.len(), 1);
        assert!(prev.svgs[0].contains("<svg"));
    }

    // Dry-run auto-split packs Preface + both Parts up to target without mutating,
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
    // Short Preface + small Parts pack into ONE book at target 300pp instead of 3 tiny books.
    assert_eq!(preview.volumes.len(), 1);
    assert!(preview.suggestion.is_some());
    // Distinct group_ids despite identical titles "Interlude".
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
                caption_placements: false,
                own_only: false,
                case_sensitive: true,
                include_titles: false,
                whole_word: true,
                regex: false,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            true,
        )
        .unwrap();
    let dry_ver = dry_rep.state_version;
    // Mutate project to advance state_version.
    session
        .update_node(NodeId(100), Some("Opening Note".into()), None, None)
        .unwrap();
    assert_ne!(session.state_version(), dry_ver);

    let stale_rep = session
        .execute(CoreCommand::EditText(EditTextCommand::Replace(
            ReplaceTextArgs {
                scope_node_ids: None,
                find: "bindery".into(),
                replace: Some("atelier".into()),
                options: ReplaceOptions {
                    caption_placements: false,
                    own_only: false,
                    case_sensitive: true,
                    include_titles: false,
                    whole_word: true,
                    regex: false,
                    samples: SampleWindow::default(),
                    skip: None,
                    only: None,
                },
                dry_run: false,
                expected_state_version: Some(dry_ver),
            },
        )))
        .err()
        .expect("stale replace must fail with StalePreview");
    assert_eq!(stale_rep.code(), ErrorCode::StalePreview);

    let stale_smart = session
        .execute(CoreCommand::EditText(EditTextCommand::SmartTypography(
            SmartTypographyArgs {
                scope_node_ids: None,
                options: SmartTypographyOptions::default(),
                dry_run: false,
                expected_state_version: Some(dry_ver),
            },
        )))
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

    // Matching current state_version succeeds and renders explicit subtitle_pattern.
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

    // Performance ratchet: 200 dry-run split previews on a 3,000-chapter book stay fast via LeafEstimateTable cache.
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
fn split_preview_parity_stale_guard_divider_and_container_packing_invariants() {
    use quire_core::command::{CoreCommand, PhysicalSplitsCommand, PreviewChapterArgs};
    use quire_core::error::ErrorCode;
    use quire_core::typeset::{PreviewFormat, PreviewPageKind};

    // Preview/apply parity on empty-title validation, per-volume layout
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

    // Split dry-runs enforce expected_state_version consistently.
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

    // page_kind: DividerPage rejects continued containers, and page_kind rejects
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
            added_page_id: None,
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
            added_page_id: None,
        }))
        .err()
        .expect("non-zero page_offset with page_kind must be rejected");
    assert_eq!(offset_err.code(), ErrorCode::InvalidInput);

    // respect_containers=true merges trailing units within 18% tolerance and routes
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

fn tiny_png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let mut img = image::RgbImage::new(w, h);
    for p in img.pixels_mut() {
        *p = image::Rgb(rgb);
    }
    let mut out = Vec::new();
    let mut cur = std::io::Cursor::new(&mut out);
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut cur, image::ImageFormat::Png)
        .expect("encode png");
    out
}

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut buf = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, data) in entries {
            zw.start_file(*name, opts).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    buf
}

#[test]
fn illustrations_batch_replace_zip_loose_undo_headroom_and_asset_intake() {
    use quire_core::error::ErrorCode;
    use quire_core::images::{
        AssetBatchPayload, AssetBatchRowStatus, MAX_IMAGE_ASSET_BYTES, StagedBatchFileInput,
    };
    use quire_core::model::{AssetId, AssetStore};

    let png_a_old = tiny_png(4, 4, [20, 40, 60]);
    let png_b_old = tiny_png(4, 4, [60, 40, 20]);
    let png_c_old = tiny_png(4, 4, [10, 80, 10]);
    let png_d_old = tiny_png(4, 4, [80, 10, 80]);

    let mut assets = AssetStore::default();
    assets.insert("plate-a.png", "image/png", png_a_old.clone());
    assets.insert("plate-b.png", "image/png", png_b_old.clone());
    assets.insert("plate-c.png", "image/png", png_c_old.clone());
    assets.insert("plate-d.png", "image/png", png_d_old.clone());

    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Atlas".into(),
            authors: vec!["M. Cartographer".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: AssetId("plate-a.png".into()),
                    alt: "Plate A".into(),
                    caption: Some("Plate A".into()),
                },
                Block::Image {
                    asset_id: AssetId("plate-b.png".into()),
                    alt: "Plate B".into(),
                    caption: None,
                },
                Block::Image {
                    asset_id: AssetId("plate-c.png".into()),
                    alt: "Plate C".into(),
                    caption: None,
                },
                Block::Image {
                    asset_id: AssetId("plate-d.png".into()),
                    alt: "Plate D".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };

    let mut session = common::make_session(work, false).unwrap();
    let imgs = session.inspect_images(1).unwrap();
    let exp_a = imgs
        .iter()
        .find(|d| d.asset_id.0 == "plate-a.png")
        .and_then(|d| d.export_name.clone())
        .expect("export_name for plate-a");
    let exp_b = imgs
        .iter()
        .find(|d| d.asset_id.0 == "plate-b.png")
        .and_then(|d| d.export_name.clone())
        .expect("export_name for plate-b");
    let exp_c = imgs
        .iter()
        .find(|d| d.asset_id.0 == "plate-c.png")
        .and_then(|d| d.export_name.clone())
        .expect("export_name for plate-c");
    let exp_d = imgs
        .iter()
        .find(|d| d.asset_id.0 == "plate-d.png")
        .and_then(|d| d.export_name.clone())
        .expect("export_name for plate-d");
    let exp_b_stem = exp_b.rsplit_once('.').map(|(s, _)| s).unwrap_or(&exp_b);

    let png_a_new = tiny_png(16, 16, [200, 10, 10]);
    let svg_b_new =
        br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><rect width="100" height="100"/></svg>"#
            .to_vec();
    let extra_png = tiny_png(8, 8, [50, 50, 50]);

    let zip_bytes = build_zip(&[
        ("__MACOSX/._plate-a.png", b"junk"),
        (".DS_Store", b"junk"),
        ("Thumbs.db", b"junk"),
        (&format!("exports/{exp_a}"), &png_a_new),
        (&format!("exports/{exp_b_stem}.svg"), &svg_b_new),
        (&format!("exports/{exp_c}"), &png_c_old),
        (&format!("exports/{exp_d}"), b"not a valid image"),
        ("exports/unrelated-extra.png", &extra_png),
    ]);

    // 1. Stage ZIP batch: OS metadata skipped, exact + stem extension match + unchanged + unreadable + unmatched.
    let staged = session
        .stage_book_asset_batch(
            AssetBatchPayload::Zip {
                filename: Some("plates.zip".into()),
                bytes: zip_bytes.clone(),
            },
            Some(1),
        )
        .expect("stage zip batch");
    assert_eq!(staged.matched_count, 2, "{staged:?}");
    assert_eq!(staged.unchanged_count, 1, "{staged:?}");
    assert_eq!(staged.unreadable_count, 1, "{staged:?}");
    assert_eq!(staged.unmatched_count, 1, "{staged:?}");
    assert_eq!(staged.over_limit_bytes, 0);
    let row_a = staged
        .rows
        .iter()
        .find(|r| r.matched_asset_id.as_ref().map(|a| a.0.as_str()) == Some("plate-a.png"))
        .expect("row for plate-a");
    assert_eq!(row_a.status, AssetBatchRowStatus::Matched);
    assert!(row_a.dpi_after.unwrap() > row_a.dpi_before.unwrap());
    let row_b = staged
        .rows
        .iter()
        .find(|r| r.matched_asset_id.as_ref().map(|a| a.0.as_str()) == Some("plate-b.png"))
        .expect("row for plate-b");
    assert_eq!(row_b.status, AssetBatchRowStatus::Matched);

    // 2. StalePreview guard when state changes before apply.
    let stale_ver = staged.state_version;
    session
        .update_node(NodeId(1), Some("Chapter One".into()), None, None)
        .unwrap();
    let stale_err = session
        .apply_book_asset_batch(&staged.batch_id, None, Some(stale_ver))
        .expect_err("stale batch apply must fail");
    assert_eq!(stale_err.code(), ErrorCode::StalePreview);

    // 3. Re-stage and apply all matched in ONE atomic undo step.
    let staged2 = session
        .stage_book_asset_batch(
            AssetBatchPayload::Zip {
                filename: Some("plates.zip".into()),
                bytes: zip_bytes,
            },
            Some(1),
        )
        .unwrap();
    // Eviction: first batch_id is no longer valid after staging a new batch.
    assert!(
        session
            .apply_book_asset_batch(&staged.batch_id, None, None)
            .is_err()
    );
    let applied = session
        .apply_book_asset_batch(&staged2.batch_id, None, Some(staged2.state_version))
        .expect("apply batch");
    assert_eq!(applied.replaced_count, 2);
    assert_eq!(
        session.get_asset(&AssetId("plate-a.png".into())).unwrap().1,
        png_a_new.as_slice()
    );
    assert_eq!(
        session.get_asset(&AssetId("plate-b.png".into())).unwrap().0,
        "image/svg+xml"
    );
    // Single undo restores BOTH assets and their original MIME/bytes.
    session.undo().expect("single undo reverts entire batch");
    assert_eq!(
        session.get_asset(&AssetId("plate-a.png".into())).unwrap().1,
        png_a_old.as_slice()
    );
    assert_eq!(
        session.get_asset(&AssetId("plate-b.png".into())).unwrap().0,
        "image/png"
    );
    assert_eq!(
        session.get_asset(&AssetId("plate-b.png".into())).unwrap().1,
        png_b_old.as_slice()
    );
    // Single redo re-applies BOTH assets.
    session.redo().expect("single redo re-applies entire batch");
    assert_eq!(
        session.get_asset(&AssetId("plate-a.png".into())).unwrap().1,
        png_a_new.as_slice()
    );
    assert_eq!(
        session.get_asset(&AssetId("plate-b.png".into())).unwrap().0,
        "image/svg+xml"
    );

    // 4. Loose files: ambiguous stem collision + too_large short-circuit + discard.
    let loose = session
        .stage_book_asset_batch(
            AssetBatchPayload::Files(vec![
                StagedBatchFileInput {
                    filename: format!("{exp_b_stem}.png"),
                    mime: Some("image/png".into()),
                    bytes: tiny_png(10, 10, [1, 2, 3]),
                    declared_size_bytes: None,
                },
                StagedBatchFileInput {
                    filename: format!("{exp_b_stem}.svg"),
                    mime: Some("image/svg+xml".into()),
                    bytes: svg_b_new.clone(),
                    declared_size_bytes: None,
                },
                StagedBatchFileInput {
                    filename: exp_a.clone(),
                    mime: Some("image/png".into()),
                    bytes: Vec::new(),
                    declared_size_bytes: Some(MAX_IMAGE_ASSET_BYTES + 1),
                },
            ]),
            Some(1),
        )
        .expect("stage loose files");
    assert_eq!(loose.ambiguous_count, 2, "{loose:?}");
    assert_eq!(loose.too_large_count, 1, "{loose:?}");
    assert!(session.discard_book_asset_batch(Some(&loose.batch_id)));
    assert!(!session.discard_book_asset_batch(Some(&loose.batch_id)));

    // 5. Custom asset intake sniffs real MIME over spoofed MIME and rejects corrupt data.
    let aid = session
        .add_custom_asset("verso-ornament", "image/jpeg", png_a_new.clone())
        .expect("sniffed PNG succeeds despite spoofed jpeg mime");
    assert_eq!(session.get_asset(&aid).unwrap().0, "image/png");
    assert!(
        session
            .add_custom_asset("bad-ornament", "image/png", b"corrupt".to_vec())
            .is_err()
    );

    // 6. L4 PDF gating: batch staging fails with UnsupportedForPdf on PDF projects.
    let pdf_bytes = quire_core::impose::generate_calibration_sheet_pdf(
        &quire_core::impose::ImpositionSpec::default(),
    )
    .unwrap();
    let mut pdf_sess = QuireSession::new();
    pdf_sess.import_pdf(Some("sheet.pdf"), pdf_bytes).unwrap();
    let pdf_err = pdf_sess
        .stage_book_asset_batch(AssetBatchPayload::Files(Vec::new()), Some(1))
        .expect_err("batch replace must be blocked on PDF");
    assert_eq!(pdf_err.code(), ErrorCode::UnsupportedForPdf);
}

#[test]
fn book_pages_sequence_end_page_locales_added_pages_and_dry_run() {
    use quire_core::archive::export_project_archive;
    use quire_core::command::{CoreCommand, CoreOutput, PreviewChapterArgs};
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::error::ErrorCode;
    use quire_core::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, PageArtworkFraming,
    };
    use quire_core::session::TypographyPatch;
    use quire_core::structure::BookPageKey;
    use quire_core::typeset::{PreviewFormat, PreviewPageKind};

    // 1. Localized end-page defaults across supported locales.
    for (lang, expected_prefix) in [
        ("en", "End of "),
        ("pt-BR", "Fim de "),
        ("es", "Fin de "),
        ("fr", "Fin de "),
        ("de", "Ende von "),
    ] {
        let mut work = make_flat_work(2, 40);
        work.metadata.language = Some(lang.into());
        work.metadata.title = "Chronicle".into();
        let sess = common::make_session(work, false).unwrap();
        let view = sess.get_volume_settings(1).unwrap();
        let end_lines = view
            .end_page_lines
            .as_ref()
            .expect("end_page_lines present on EPUB volume");
        assert!(
            end_lines.title.starts_with(expected_prefix),
            "lang {lang}: got {:?}",
            end_lines.title
        );
    }

    // 2. Structured work with Part I + Part II, TOC enabled, added pages in multiple slots,
    //    dry-run impact preview, live AddedPage SVG preview, full compile, and .quire round-trip.
    let mut work = make_flat_work(2, 120);
    work.metadata.title = "Book of Crafts".into();
    let mut sess = common::make_session(work, true).unwrap();
    let part1 = sess
        .group_literary(NodeKind::Part, "Part One".into(), &[NodeId(1)])
        .unwrap();
    let _part2 = sess
        .group_literary(NodeKind::Part, "Part Two".into(), &[NodeId(2)])
        .unwrap();
    let art_id = sess
        .add_custom_asset("frontispiece", "image/png", tiny_png(64, 96, [40, 60, 80]))
        .unwrap();

    let added = vec![
        AddedPage {
            id: "half-title".into(),
            kind: AddedPageKind::HalfTitle,
            position: AddedPagePosition::BeforeTitle,
            starts_on: AddedPageStart::Recto,
            name: String::new(),
            heading: Some("Book of Crafts".into()),
            text: None,
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        },
        AddedPage {
            id: "verso-credits".into(),
            kind: AddedPageKind::Credits,
            position: AddedPagePosition::AfterTitle,
            starts_on: AddedPageStart::NextPage,
            name: "Copyright".into(),
            heading: Some("Colophon".into()),
            text: Some("Set in Liberation Serif.\nPrinted in the bindery.".into()),
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        },
        AddedPage {
            id: "dedication-1".into(),
            kind: AddedPageKind::Dedication,
            position: AddedPagePosition::AfterContents,
            starts_on: AddedPageStart::Recto,
            name: String::new(),
            heading: None,
            text: Some("For the binders.".into()),
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: true,
            enabled: true,
        },
        AddedPage {
            id: "epigraph-art".into(),
            kind: AddedPageKind::Epigraph,
            position: AddedPagePosition::AfterDivider { node_id: part1 },
            starts_on: AddedPageStart::Recto,
            name: "Frontispiece".into(),
            heading: None,
            text: Some("Craft endures.".into()),
            source: Some("Old Proverb".into()),
            asset_id: Some(art_id),
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        },
        AddedPage {
            id: "blank-before-end".into(),
            kind: AddedPageKind::BlankLeaf,
            position: AddedPagePosition::BeforeEnd,
            starts_on: AddedPageStart::NextPage,
            name: String::new(),
            heading: None,
            text: None,
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        },
    ];

    let patch = TypographyPatch {
        toc: Some(quire_core::session::TocPatch {
            enabled: Some(true),
            ..Default::default()
        }),
        include_end_page: Some(true),
        added_pages: Some(added.clone()),
        ..Default::default()
    };

    // Dry-run impact preview does not mutate state.
    let v_before = sess.state_version();
    let dry = sess
        .preview_typography_impact(1, patch.clone(), Some(v_before))
        .expect("dry run typography impact");
    assert_eq!(sess.state_version(), v_before);
    assert!(
        dry.delta_pages > 0,
        "adding 5 binder pages + TOC + end page must increase estimated pages: {dry:?}"
    );
    assert!(
        dry.book_pages
            .iter()
            .any(|e| matches!(&e.key, BookPageKey::AddedPage { id } if id == "dedication-1"))
    );
    assert!(
        dry.book_pages
            .iter()
            .any(|e| matches!(e.key, BookPageKey::ContentsPage))
    );

    // StalePreview guard on dry-run and apply.
    let stale_dry = sess
        .preview_typography_impact(1, patch.clone(), Some(v_before + 99))
        .expect_err("stale dry run must fail");
    assert_eq!(stale_dry.code(), ErrorCode::StalePreview);

    // Apply patch and inspect VolumeSettingsView.book_pages.
    let settings = sess
        .set_typography_with_version(1, patch, Some(v_before))
        .expect("apply added pages");
    assert_eq!(settings.layout.added_pages.len(), 5);
    let keys: Vec<&BookPageKey> = settings.book_pages.iter().map(|e| &e.key).collect();
    let idx_half = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::AddedPage { id } if id == "half-title"))
        .expect("half-title in book_pages");
    let idx_title = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::TitlePage))
        .expect("title_page in book_pages");
    let idx_credits = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::AddedPage { id } if id == "verso-credits"))
        .expect("verso-credits in book_pages");
    let idx_toc = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::ContentsPage))
        .expect("contents_page in book_pages");
    let idx_ded = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::AddedPage { id } if id == "dedication-1"))
        .expect("dedication-1 in book_pages");
    let idx_end = keys
        .iter()
        .position(|k| matches!(k, BookPageKey::EndPage))
        .expect("end_page in book_pages");
    assert!(idx_half < idx_title && idx_title < idx_credits && idx_credits < idx_toc);
    assert!(idx_toc < idx_ded && idx_ded < idx_end);

    // Preview individual AddedPage via CoreCommand::PreviewChapter.
    let out = sess
        .execute(CoreCommand::PreviewChapter(PreviewChapterArgs {
            volume_id: 1,
            node_id: None,
            max_pages: 1,
            page_offset: 0,
            allow_unassigned: false,
            format: PreviewFormat::Svg,
            page_kind: Some(PreviewPageKind::AddedPage),
            added_page_id: Some("dedication-1".into()),
        }))
        .expect("preview added_page SVG");
    let CoreOutput::ChapterPreview(prev) = out else {
        panic!("expected ChapterPreview");
    };
    assert_eq!(prev.rendered_pages, 1);
    assert!(prev.svgs[0].contains("<svg"));

    // Full compile emits ContentsPage and AddedPage markers in diagnostics.special_pages.
    let diag = sess
        .compile_and_inspect(1)
        .expect("compile book with added pages");
    assert!(
        diag.special_pages
            .iter()
            .any(|p| p.kind == SpecialPageKind::ContentsPage),
        "expected ContentsPage marker: {:?}",
        diag.special_pages
    );
    assert!(
        diag.special_pages
            .iter()
            .any(|p| p.kind == SpecialPageKind::AddedPage
                && p.added_page_id.as_deref() == Some("dedication-1")),
        "expected AddedPage dedication-1 marker: {:?}",
        diag.special_pages
    );

    // .quire archive round-trip preserves added_pages and referenced artwork.
    let archive_bytes = export_project_archive(sess.project().unwrap()).unwrap();
    let mut reloaded = QuireSession::new();
    reloaded.load_project_archive(&archive_bytes).unwrap();
    let reloaded_settings = reloaded.get_volume_settings(1).unwrap();
    assert_eq!(reloaded_settings.layout.added_pages.len(), 5);
    assert_eq!(reloaded_settings.layout.added_pages[0].id, "half-title");

    // Validation rejects dangling AfterDivider node_id and >32 added pages.
    let mut bad_page = added[0].clone();
    bad_page.id = "bad-div".into();
    bad_page.position = AddedPagePosition::AfterDivider {
        node_id: NodeId(9999),
    };
    assert!(
        sess.set_typography(
            1,
            TypographyPatch {
                added_pages: Some(vec![bad_page]),
                ..Default::default()
            },
        )
        .is_err()
    );
}

#[test]
fn selecting_a_part_title_preserves_its_children_and_round_trips_through_history() {
    use quire_core::edit::{ChangeOccurrence, ReplaceOptions, SmartTypographyOptions};

    for smart in [false, true] {
        let mut work = make_flat_work(2, 1);
        let mut chapters = std::mem::take(&mut work.tree);
        chapters[0].title = "Chapter...".into();
        work.tree.push(LiteraryNode {
            id: NodeId(3),
            kind: NodeKind::Part,
            title: "Part...".into(),
            blocks: Vec::new(),
            children: chapters,
        });
        let mut session = common::make_session(work, false).unwrap();
        let only = Some(vec![ChangeOccurrence {
            node_id: NodeId(3),
            block_index: None,
            ordinal: 0,
        }]);
        if smart {
            let report = session
                .apply_smart_typography_with(
                    None,
                    false,
                    &SmartTypographyOptions {
                        only,
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(report.substitutions, 1);
            assert_eq!(report.by_node[0].own_count, Some(1));
        } else {
            let report = session
                .replace_text_with(
                    None,
                    "...",
                    "…",
                    &ReplaceOptions {
                        caption_placements: false,
                        own_only: false,
                        case_sensitive: true,
                        include_titles: true,
                        whole_word: false,
                        regex: false,
                        samples: Default::default(),
                        skip: None,
                        only,
                    },
                    false,
                )
                .unwrap();
            assert_eq!(report.replacements, 1);
            assert_eq!(report.by_node[0].own_count, Some(1));
        }
        let check = |session: &QuireSession, expected: &str| {
            let part = &session.project().unwrap().work().unwrap().tree[0];
            assert_eq!(part.title, expected);
            assert_eq!(part.children[0].title, "Chapter...");
        };
        check(&session, "Part…");
        session.undo().unwrap();
        check(&session, "Part...");
        session.redo().unwrap();
        check(&session, "Part…");
    }
}

/// A match can come back exactly as it was, all of it put back or one space for one space. That is
/// no edit: Redo, the state version and the compiled book survive it.
#[test]
fn a_replacement_that_leaves_the_text_as_it_was_keeps_redo_and_the_compiled_book() {
    use quire_core::command::{CoreOutput, EditTextCommand, ReplaceTextArgs};
    use quire_core::edit::{ReplaceOptions, parse_inlines_markup};

    let mut work = make_flat_work(1, 1);
    let markup = "Sewn on <i>five</i> cords,<br/>then <b>glued</b>.<fn>Wheat paste.</fn>";
    let content = parse_inlines_markup(markup).unwrap();
    work.tree[0].blocks = vec![Block::paragraph(content)];
    let mut session = common::make_session(work, true).unwrap();
    session
        .replace_text(None, "five", "six", true, false, false)
        .unwrap();
    session.undo().unwrap();
    session.compile_and_inspect(1).unwrap();

    let state = |session: &QuireSession| {
        (
            session.state_version(),
            (session.undo_depth(), session.redo_depth()),
            session.compiled_pdf(1).map(<[u8]>::to_vec),
            session.project().unwrap().work().unwrap().tree[0]
                .blocks
                .clone(),
        )
    };
    let before = state(&session);
    assert_eq!(before.1, (0, 1));
    assert!(before.2.is_some());
    for (find, replace, regex) in [
        ("(.+)", Some("$0"), true),
        ("(.+)", Some("$1"), true),
        (r"(\w+) (\w+)", Some("$1 $2"), true),
        (r"\s+", Some(" "), true),
        (" ", Some(" "), false),
        ("five", Some("five"), false),
        // A search on its way to a replacement changes nothing either.
        (r"\w+", None, true),
    ] {
        for dry_run in [true, false] {
            let result = session.execute(CoreCommand::EditText(EditTextCommand::Replace(
                ReplaceTextArgs {
                    scope_node_ids: None,
                    find: find.into(),
                    replace: replace.map(Into::into),
                    options: ReplaceOptions {
                        caption_placements: false,
                        own_only: false,
                        case_sensitive: true,
                        include_titles: true,
                        whole_word: false,
                        regex,
                        samples: Default::default(),
                        skip: None,
                        only: None,
                    },
                    dry_run,
                    expected_state_version: Some(before.0),
                },
            )));
            match result {
                Ok(CoreOutput::TextReplaced(report)) => {
                    assert!(report.matches > 0, "{find}");
                    assert_eq!(report.replacements, 0, "{find}");
                    assert_eq!(report.samples.is_empty(), replace.is_some(), "{find}");
                    assert_eq!(report.state_version, before.0);
                }
                Err(SessionError::InvalidInput(_)) if replace.is_none() && !dry_run => {}
                other => panic!("{find}: {:?}", other.err()),
            }
            assert!(state(&session) == before, "{find} -> {replace:?}");
        }
    }

    // A match that changes is an edit again.
    let report = session
        .replace_text(None, "five", "5", true, false, false)
        .unwrap();
    assert_eq!((report.matches, report.replacements), (1, 1));
    assert_eq!((session.undo_depth(), session.redo_depth()), (1, 0));
    assert!(session.state_version() > before.0 && session.compiled_pdf(1).is_none());
}

/// A part can have a title, and an introduction with more changes than a review lists. An edit of the
/// part alone makes all of them but the ones left out, and none in its chapters.
#[test]
fn an_edit_of_a_part_alone_makes_all_of_its_changes_and_none_in_its_chapters() {
    use quire_core::command::{CoreOutput, EditTextCommand, ReplaceTextArgs, SmartTypographyArgs};
    use quire_core::edit::{ChangeOccurrence, ReplaceOptions, SmartTypographyOptions};
    use quire_core::policy::MAX_PREVIEW_CHANGES;

    let dashes = MAX_PREVIEW_CHANGES + 1;
    let text = |text: &str| Block::paragraph(vec![Inline::Text(text.into())]);
    let part = |id: u32, introduction: Vec<Block>| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: "Boards -- one".into(),
        blocks: introduction,
        children: vec![LiteraryNode {
            id: NodeId(id + 1),
            kind: NodeKind::Chapter,
            title: "Boards -- two".into(),
            blocks: vec![text("Glued -- then sewn.")],
            children: Vec::new(),
        }],
    };
    let mut work = make_flat_work(1, 1);
    work.tree = vec![
        part(10, Vec::new()),
        part(20, vec![text(&"a -- ".repeat(dashes))]),
    ];
    let mut session = common::make_session(work, false).unwrap();
    let texts = |session: &QuireSession| -> Vec<(NodeId, String, Vec<Block>)> {
        (session.project().unwrap().work().unwrap().tree.iter())
            .flat_map(|part| std::iter::once(part).chain(&part.children))
            .map(|node| (node.id, node.title.clone(), node.blocks.clone()))
            .collect()
    };
    let before = texts(&session);
    let left_out = |id: u32| ChangeOccurrence {
        node_id: NodeId(id),
        block_index: Some(0),
        ordinal: MAX_PREVIEW_CHANGES,
    };
    let edit = |scope: Option<u32>, smart: bool, dry_run: bool| {
        let scope_node_ids = scope.map(|id| vec![NodeId(id)]);
        let skip = scope.map(|id| vec![left_out(id)]);
        CoreCommand::EditText(if smart {
            EditTextCommand::SmartTypography(SmartTypographyArgs {
                scope_node_ids,
                options: SmartTypographyOptions {
                    own_only: true,
                    skip,
                    ..Default::default()
                },
                dry_run,
                expected_state_version: None,
            })
        } else {
            EditTextCommand::Replace(ReplaceTextArgs {
                scope_node_ids,
                find: "--".into(),
                replace: Some("—".into()),
                options: ReplaceOptions {
                    caption_placements: false,
                    own_only: true,
                    case_sensitive: true,
                    include_titles: true,
                    whole_word: false,
                    regex: false,
                    samples: Default::default(),
                    skip,
                    only: None,
                },
                dry_run,
                expected_state_version: None,
            })
        })
    };
    // The title of the part, and all but the last dash of its introduction.
    for (id, changes) in [(10, 1), (20, 1 + dashes - 1)] {
        for smart in [false, true] {
            for dry_run in [true, false] {
                let (made, nodes) = match session.execute(edit(Some(id), smart, dry_run)).unwrap() {
                    CoreOutput::TextReplaced(report) => (
                        report.replacements,
                        report
                            .by_node
                            .iter()
                            .map(|n| (n.node_id, n.count))
                            .collect(),
                    ),
                    CoreOutput::SmartTypography(report) => (
                        report.substitutions,
                        (report.by_node.iter())
                            .map(|n| (n.node_id, n.substitutions))
                            .collect::<Vec<_>>(),
                    ),
                    _ => panic!("a text edit reports its changes"),
                };
                assert_eq!((made, nodes), (changes, vec![(NodeId(id), changes)]));
            }
            for (before, after) in before.iter().zip(texts(&session)) {
                if after.0 != NodeId(id) {
                    assert_eq!(after, *before);
                    continue;
                }
                assert_eq!(after.1, "Boards — one");
                let text: String = after.2.iter().map(Block::plain_text).collect();
                assert_eq!(text.matches("--").count(), after.2.len());
            }
            session.undo().unwrap();
            assert_eq!(texts(&session), before);
        }
    }
    // It names the nodes to read, so it needs some, and they must be there.
    for scope in [None, Some(99)] {
        for smart in [false, true] {
            let refused = session.execute(edit(scope, smart, false)).err();
            assert!(
                matches!(refused, Some(SessionError::InvalidInput(_))),
                "{refused:?}"
            );
        }
    }
}

#[test]
fn edit_proofing_skip_only_diff_marks_spans_caps_and_container_sums() {
    use quire_core::edit::{
        ChangeOccurrence, ReadChapterOptions, ReplaceOptions, SampleLocationKind, SampleWindow,
        SmartRule, SmartTypographyOptions, TextFormat,
    };
    use quire_core::error::ErrorCode;
    use quire_core::model::{AssetId, AssetStore, ImageSpecPatch, PlainSpanKind};

    let mut assets = AssetStore::default();
    assets.insert("fig1.png", "image/png", tiny_png(4, 4, [10, 20, 30]));

    let work = Work {
        metadata: WorkMetadata {
            title: "Proofing Test".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part Alpha".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Alpha One".into(),
                    blocks: vec![
                        Block::heading(2, vec![Inline::Text("Alpha Heading".into())]),
                        Block::paragraph(vec![
                            Inline::Text("😀 ".into()),
                            Inline::Text("alpha ".into()),
                            Inline::Footnote(vec![Inline::Text("alpha note".into())]),
                            Inline::Text(" and ".into()),
                            Inline::Strong(vec![Inline::Text("alpha".into())]),
                            Inline::LineBreak,
                            Inline::Ruby {
                                base: "漢字".into(),
                                annotation: "かんじ".into(),
                            },
                        ]),
                        Block::paragraph(vec![Inline::Text(
                            "Wait -- \"quoted\" and 'single'...".into(),
                        )]),
                        Block::Image {
                            asset_id: AssetId("fig1.png".into()),
                            alt: "fig".into(),
                            caption: Some("alpha source caption".into()),
                        },
                    ],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter Two".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Another alpha -- \"here\".".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        assets,
        ..Default::default()
    };

    let mut sess = common::make_session(work, false).unwrap();
    // Set caption_override on fig1.png to test SampleLocationKind::CaptionOverride.
    sess.configure_image(
        AssetId("fig1.png".into()),
        ImageSpecPatch {
            caption_override: Some(Some("alpha override caption".into())),
            ..Default::default()
        },
    )
    .unwrap();

    // 1. plain_spans carries exact UTF-16 offsets (after non-BMP emoji "😀" = 2 UTF-16 code units).
    let view = sess
        .read_chapter_with(NodeId(1), 0, 10, ReadChapterOptions::default())
        .unwrap();
    let p_block = &view.blocks[1];
    let fn_span = p_block
        .plain_spans
        .iter()
        .find(|s| s.kind == PlainSpanKind::Footnote)
        .expect("footnote plain_span");
    let lb_span = p_block
        .plain_spans
        .iter()
        .find(|s| s.kind == PlainSpanKind::LineBreak)
        .expect("line_break plain_span");
    let ruby_span = p_block
        .plain_spans
        .iter()
        .find(|s| s.kind == PlainSpanKind::Ruby)
        .expect("ruby plain_span");
    assert_eq!(ruby_span.annotation.as_deref(), Some("かんじ"));
    let utf16: Vec<u16> = p_block.text.encode_utf16().collect();
    assert_eq!(
        String::from_utf16(&utf16[fn_span.start..fn_span.end]).unwrap(),
        " [alpha note]"
    );
    assert_eq!(
        String::from_utf16(&utf16[lb_span.start..lb_span.end]).unwrap(),
        " "
    );
    assert_eq!(
        String::from_utf16(&utf16[ruby_span.start..ruby_span.end]).unwrap(),
        "漢字"
    );

    // 2. Plain newline returns ErrorCode::PlainNewlineUnsupported; markup <br/> works.
    let nl_err = sess
        .edit_block_with(
            NodeId(1),
            2,
            Some("line1\nline2".into()),
            TextFormat::Plain,
            None,
        )
        .expect_err("plain newline must fail");
    assert_eq!(nl_err.code(), ErrorCode::PlainNewlineUnsupported);

    // 3. Dry-run replace returns DiffMarks, UTF-16 offsets,
    //    SampleLocationKind, block_start/block_end window, and container sums.
    let dry = sess
        .replace_text_with(
            None,
            "alpha",
            "OMEGA",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: false,
                include_titles: true,
                whole_word: true,
                regex: false,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            true,
        )
        .unwrap();
    let part_entry = dry
        .by_node
        .iter()
        .find(|n| n.node_id == NodeId(10))
        .expect("Part Alpha container sum in by_node");
    assert!(part_entry.is_container);
    assert_eq!(part_entry.own_count, Some(1));
    let ch1_count = dry
        .by_node
        .iter()
        .find(|n| n.node_id == NodeId(1))
        .unwrap()
        .count;
    let ch2_count = dry
        .by_node
        .iter()
        .find(|n| n.node_id == NodeId(2))
        .unwrap()
        .count;
    // Part Alpha itself has "Alpha" in its title (1) + ch1 + ch2.
    assert_eq!(part_entry.count, 1 + ch1_count + ch2_count);

    // Check SampleLocationKind variants.
    assert!(
        dry.samples
            .iter()
            .any(|s| s.node_id == NodeId(1) && s.location_kind == SampleLocationKind::Title)
    );
    assert!(dry.samples.iter().any(|s| s.node_id == NodeId(1)
        && s.block_index == Some(0)
        && s.location_kind == SampleLocationKind::Heading));
    assert!(dry.samples.iter().any(|s| s.node_id == NodeId(1)
        && s.block_index == Some(3)
        && s.location_kind == SampleLocationKind::CaptionOverride));
    let p_sample = dry
        .samples
        .iter()
        .find(|s| s.node_id == NodeId(1) && s.block_index == Some(1))
        .expect("paragraph sample");
    let changed_segs: Vec<_> = p_sample
        .segments
        .iter()
        .filter(|s| s.after.is_some())
        .collect();
    assert_eq!(changed_segs.len(), 3, "{changed_segs:?}");
    assert_eq!(
        changed_segs.iter().map(|s| s.ordinal).collect::<Vec<_>>(),
        vec![Some(0), Some(1), Some(2)]
    );
    // Verify UTF-16 plain_start/plain_end slice back to "alpha" in the block's plain text!
    for seg in &changed_segs {
        let s_idx = seg.plain_start.expect("plain_start");
        let e_idx = seg.plain_end.expect("plain_end");
        assert_eq!(String::from_utf16(&utf16[s_idx..e_idx]).unwrap(), "alpha");
        assert!(!seg.marks.is_empty(), "DiffMark leaf path expected");
    }

    // Block-range SampleWindow filters strictly to [1, 2).
    let ranged = sess
        .replace_text_with(
            None,
            "alpha",
            "OMEGA",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: false,
                include_titles: true,
                whole_word: true,
                regex: false,
                samples: SampleWindow {
                    node_id: Some(NodeId(1)),
                    block_start: Some(1),
                    block_end: Some(2),
                    ..SampleWindow::default()
                },
                skip: None,
                only: None,
            },
            true,
        )
        .unwrap();
    assert_eq!(ranged.samples.len(), 1);
    assert_eq!(ranged.samples[0].block_index, Some(1));

    // Apply ONLY occurrence #1 (the footnote match inside block 1)!
    let single = sess
        .replace_text_with(
            None,
            "alpha",
            "OMEGA",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: false,
                include_titles: false,
                whole_word: true,
                regex: false,
                samples: SampleWindow::default(),
                skip: None,
                only: Some(vec![ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(1),
                    ordinal: 1,
                }]),
            },
            false,
        )
        .unwrap();
    assert_eq!(single.replacements, 1);
    let after_single = sess.read_chapter(NodeId(1), 1, 1).unwrap().blocks[0]
        .text
        .clone();
    assert!(
        after_single.contains("alpha  [OMEGA note] and alpha"),
        "expected ONLY footnote ordinal 1 replaced, got: {after_single:?}"
    );
    sess.undo().unwrap();

    // 4. Replacement caps: >4096 char replacement rejected on dry-run & apply; >512 KiB block rejected.
    let huge_repl = "x".repeat(4097);
    assert!(
        sess.replace_text_with(
            None,
            "alpha",
            &huge_repl,
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: false,
                include_titles: false,
                whole_word: false,
                regex: false,
                samples: SampleWindow::default(),
                skip: None,
                only: None,
            },
            true,
        )
        .is_err()
    );
    // Mutual exclusion of skip + only.
    assert!(
        sess.replace_text_with(
            None,
            "alpha",
            "beta",
            &ReplaceOptions {
                caption_placements: false,
                own_only: false,
                case_sensitive: true,
                include_titles: false,
                whole_word: false,
                regex: false,
                samples: SampleWindow::default(),
                skip: Some(vec![ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(1),
                    ordinal: 0,
                }]),
                only: Some(vec![ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(1),
                    ordinal: 1,
                }]),
            },
            true,
        )
        .is_err()
    );

    // 5. smart_typography populates first_sample_by_rule even with limit: 0,
    //    includes container sums, and honors skip for occurrence 0.
    let smart_dry = sess
        .apply_smart_typography_with(
            None,
            true,
            &SmartTypographyOptions {
                caption_placements: false,
                own_only: false,
                rules: None,
                samples: SampleWindow {
                    limit: 0,
                    ..Default::default()
                },
                skip: None,
                only: None,
            },
        )
        .unwrap();
    assert!(smart_dry.samples.is_empty());
    assert!(
        smart_dry
            .first_sample_by_rule
            .contains_key(&SmartRule::Dashes),
        "{:?}",
        smart_dry.first_sample_by_rule
    );
    assert!(
        smart_dry
            .first_sample_by_rule
            .contains_key(&SmartRule::DoubleQuotes)
    );
    assert!(smart_dry.by_node.iter().any(|n| n.node_id == NodeId(10)
        && n.is_container
        && n.own_count == Some(0)
        && n.substitutions == smart_dry.substitutions));

    // Skip occurrence 0 (the `--` dash in block 2) while applying all other smart typography in Ch 1.
    let smart_skip = sess
        .apply_smart_typography_with(
            Some(&[NodeId(1)]),
            false,
            &SmartTypographyOptions {
                caption_placements: false,
                own_only: false,
                rules: None,
                samples: SampleWindow::default(),
                skip: Some(vec![ChangeOccurrence {
                    node_id: NodeId(1),
                    block_index: Some(2),
                    ordinal: 0,
                }]),
                only: None,
            },
        )
        .unwrap();
    assert!(smart_skip.substitutions >= 3);
    let ch1_b2 = sess.read_chapter(NodeId(1), 2, 1).unwrap().blocks[0]
        .text
        .clone();
    assert!(
        ch1_b2.contains("Wait -- “quoted”"),
        "ordinal 0 dash must be skipped while quotes curl: {ch1_b2:?}"
    );
}

fn make_test_added_page(
    id: &str,
    kind: quire_core::model::AddedPageKind,
    position: quire_core::model::AddedPagePosition,
    name: &str,
) -> quire_core::model::AddedPage {
    quire_core::model::AddedPage {
        id: id.into(),
        kind,
        position,
        starts_on: kind.default_starts_on(),
        name: name.into(),
        heading: None,
        text: None,
        source: None,
        asset_id: None,
        framing: Default::default(),
        list_in_contents: false,
        enabled: true,
    }
}

#[test]
fn ungrouping_container_prunes_after_divider_added_pages_and_roundtrips_archive() {
    use quire_core::model::{AddedPageKind, AddedPagePosition};

    let mut sess = common::make_session(make_flat_work(3, 120), false).unwrap();
    let part_id = sess
        .group_literary(NodeKind::Part, "Part I".into(), &[NodeId(1), NodeId(2)])
        .unwrap();

    let mut page = make_test_added_page(
        "after-part-1",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterDivider { node_id: part_id },
        "Interlude",
    );
    page.text = Some("Short interlude note.".into());
    sess.set_typography(
        1,
        TypographyPatch {
            added_pages: Some(vec![page]),
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(
        sess.get_volume_settings(1)
            .unwrap()
            .layout
            .added_pages
            .len(),
        1
    );

    // Ungrouping the part must prune its AfterDivider added page so archive export/reload stays valid.
    sess.ungroup_literary(part_id).unwrap();
    assert!(
        sess.get_volume_settings(1)
            .unwrap()
            .layout
            .added_pages
            .is_empty(),
        "AfterDivider page targeting ungrouped container must be pruned"
    );
    sess.project().unwrap().validate().unwrap();

    let archive = export_project_archive(sess.project().unwrap()).unwrap();
    let mut reloaded = QuireSession::new();
    reloaded.load_project_archive(&archive).unwrap();
    reloaded.project().unwrap().validate().unwrap();

    // Undo restores both the container and its AfterDivider added page cleanly.
    sess.undo().unwrap();
    assert_eq!(
        sess.get_volume_settings(1)
            .unwrap()
            .layout
            .added_pages
            .len(),
        1
    );
    sess.project().unwrap().validate().unwrap();
}

#[test]
fn after_divider_added_page_stays_visible_when_divider_continued_or_absent_and_validates() {
    use quire_core::model::{AddedPageKind, AddedPagePosition};
    use quire_core::structure::{BookPageInactiveReason, BookPageKey};

    let mut sess = common::make_session(make_flat_work(3, 120), false).unwrap();
    let part1_id = sess
        .group_literary(NodeKind::Part, "Part I".into(), &[NodeId(1), NodeId(2)])
        .unwrap();
    let part2_id = sess
        .group_literary(NodeKind::Part, "Part II".into(), &[NodeId(3)])
        .unwrap();

    let mut page = make_test_added_page(
        "part1-note",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterDivider { node_id: part1_id },
        "Part I Note",
    );
    page.text = Some("Context after Part I divider.".into());
    page.list_in_contents = true;
    sess.set_typography(
        1,
        TypographyPatch {
            added_pages: Some(vec![page.clone()]),
            ..Default::default()
        },
    )
    .unwrap();

    // Split across Part I so Vol 2 continues Part I (divider does NOT print in Vol 2).
    sess.set_physical_splits(vec![
        PhysicalSplitSpec {
            title: "Vol 1".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        },
        PhysicalSplitSpec {
            title: "Vol 2".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(2), NodeId(3)],
            include_toc: None,
            toc: None,
        },
    ])
    .unwrap();

    let v2 = sess.get_volume_settings(2).unwrap();
    let entry = v2
        .book_pages
        .iter()
        .find(|p| matches!(&p.key, BookPageKey::AddedPage { id } if id == "part1-note"))
        .expect("inactive AfterDivider page must remain visible in book_pages");
    assert!(!entry.enabled);
    assert_eq!(entry.page, None);
    assert_eq!(
        entry.inactive_reason,
        Some(BookPageInactiveReason::DividerContinued)
    );
    assert!(
        !v2.toc_preview
            .iter()
            .any(|e| e.added_page_id.as_deref() == Some("part1-note")),
        "inactive AfterDivider page must not appear in Vol 2 TOC preview"
    );

    // Newly anchoring an AfterDivider page to a continued divider on Vol 2 must be rejected.
    let mut new_bad = make_test_added_page(
        "brand-new-bad",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterDivider { node_id: part1_id },
        "Invalid Anchor",
    );
    new_bad.text = Some("Should fail.".into());
    let err = sess
        .set_typography(
            2,
            TypographyPatch {
                added_pages: Some(vec![page.clone(), new_bad]),
                ..Default::default()
            },
        )
        .expect_err("newly targeting a continued divider must fail");
    assert!(matches!(err, SessionError::InvalidInput(_)), "{err:?}");

    // Inherited entry can still be cleanly edited or removed on Vol 2, and targeting Part II (which prints in Vol 2) succeeds.
    let mut good_v2 = make_test_added_page(
        "part2-note",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterDivider { node_id: part2_id },
        "Part II Note",
    );
    good_v2.text = Some("Valid anchor.".into());
    sess.set_typography(
        2,
        TypographyPatch {
            added_pages: Some(vec![page, good_v2]),
            ..Default::default()
        },
    )
    .unwrap();

    // Now re-split so Part I is completely absent from Vol 2.
    sess.set_physical_splits(vec![
        PhysicalSplitSpec {
            title: "Vol 1".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2)],
            include_toc: None,
            toc: None,
        },
        PhysicalSplitSpec {
            title: "Vol 2".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(3)],
            include_toc: None,
            toc: None,
        },
    ])
    .unwrap();
    let v2_absent = sess.get_volume_settings(2).unwrap();
    let absent_entry = v2_absent
        .book_pages
        .iter()
        .find(|p| matches!(&p.key, BookPageKey::AddedPage { id } if id == "part1-note"))
        .expect("absent AfterDivider page must remain visible in book_pages");
    assert!(!absent_entry.enabled);
    assert_eq!(
        absent_entry.inactive_reason,
        Some(BookPageInactiveReason::DividerNotInVolume)
    );
}

/// The rows of Book Pages are the dividers and inserts the book prints, in print order and on their
/// pages, wherever a part with an introduction is split. No chapter is counted before its divider.
#[test]
fn book_pages_list_the_dividers_and_inserts_of_an_introduced_part_as_they_print() {
    use quire_core::diagnostics::SpecialPageKind;
    use quire_core::model::{AddedPageKind, AddedPagePosition};
    use quire_core::structure::{BookPageInactiveReason, BookPageKey};

    let part = NodeId(10);
    let mut work = make_flat_work(2, 120);
    let children = std::mem::take(&mut work.tree);
    work.tree.push(LiteraryNode {
        id: part,
        kind: NodeKind::Part,
        title: "Part I".into(),
        blocks: vec![Block::paragraph(vec![Inline::Text("An opening.".into())])],
        children,
    });
    work.next_node_id = Some(11);
    let mut note = make_test_added_page(
        "note",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterDivider { node_id: part },
        "Note",
    );
    note.text = Some("After the divider.".into());
    for books in [
        vec![vec![10, 1, 2]],
        vec![vec![10], vec![1, 2]],
        vec![vec![10, 1], vec![2]],
    ] {
        let Some(mut session) = common::make_session(work.clone(), true) else {
            return;
        };
        let patch = TypographyPatch {
            added_pages: Some(vec![note.clone()]),
            ..Default::default()
        };
        session.set_typography(1, patch).unwrap();
        let splits = books.iter().map(|ids| PhysicalSplitSpec {
            title: "Book".into(),
            subtitle: None,
            author_line: None,
            node_ids: ids.iter().copied().map(NodeId).collect(),
            include_toc: None,
            toc: None,
        });
        session.set_physical_splits(splits.collect()).unwrap();
        for (volume, ids) in (1..).zip(&books) {
            let compiled = session.compile_and_inspect(volume).unwrap();
            let printed: Vec<_> = (compiled.special_pages.into_iter())
                .filter_map(|marker| {
                    let key = match marker.kind {
                        SpecialPageKind::DividerPage => BookPageKey::DividerPage {
                            node_id: marker.node_id?,
                        },
                        SpecialPageKind::AddedPage => BookPageKey::AddedPage {
                            id: marker.added_page_id?,
                        },
                        _ => return None,
                    };
                    Some((key, Some(marker.page)))
                })
                .collect();
            assert_eq!(printed.len(), if volume == 1 { 2 } else { 0 }, "{books:?}");

            let rows = session.get_volume_settings(volume).unwrap().book_pages;
            let is_listed = |key: &BookPageKey| {
                matches!(
                    key,
                    BookPageKey::DividerPage { .. } | BookPageKey::AddedPage { .. }
                )
            };
            let (active, inactive): (Vec<_>, Vec<_>) = (rows.iter())
                .filter(|row| is_listed(&row.key))
                .partition(|row| row.enabled && row.inactive_reason.is_none());
            let active: Vec<_> = active.iter().map(|r| (r.key.clone(), r.page)).collect();
            assert_eq!(active, printed, "volume {volume} of {books:?}");
            let reasons: Vec<_> = inactive.iter().map(|row| row.inactive_reason).collect();
            let continued = Some(BookPageInactiveReason::DividerContinued);
            let expected = if volume == 1 { vec![] } else { vec![continued] };
            assert_eq!(reasons, expected, "volume {volume} of {books:?}");

            let followed: Vec<_> = (rows.iter())
                .filter(|row| row.chapters_after > 0)
                .map(|row| (is_listed(&row.key), row.chapters_after))
                .collect();
            assert_eq!(followed, [(volume == 1, ids.len())], "{books:?}");
        }
    }
}

#[test]
fn toc_preview_image_diagnostics_and_missing_glyphs_cover_added_pages() {
    use quire_core::model::{AddedPageKind, AddedPagePosition, AssetId};

    let Some(mut sess) = common::make_session(make_flat_work(2, 120), true) else {
        return;
    };

    // Tiny 2x2 solid PNG (low DPI when placed on a page).
    let tiny_png = image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 255]));
    let mut png_bytes = Vec::new();
    tiny_png
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    let art_id = sess
        .add_custom_asset("shared-added-art", "image/png", png_bytes)
        .unwrap();
    assert_eq!(art_id, AssetId("shared-added-art".into()));

    let mut page_a = make_test_added_page(
        "dedication-a",
        AddedPageKind::Dedication,
        AddedPagePosition::AfterContents,
        "Dedication",
    );
    page_a.text = Some("For all bookbinders.".into());
    page_a.asset_id = Some(art_id.clone());
    page_a.list_in_contents = true;

    let mut page_b = make_test_added_page(
        "colophon-b",
        AddedPageKind::Credits,
        AddedPagePosition::BeforeEnd,
        "Colophon",
    );
    page_b.text = Some("Printed in small editions.".into());
    page_b.asset_id = Some(art_id.clone());
    page_b.list_in_contents = true;

    let mut page_unlisted = make_test_added_page(
        "unlisted-c",
        AddedPageKind::Epigraph,
        AddedPagePosition::AfterTitle,
        "Unlisted Note",
    );
    page_unlisted.text = Some("Hidden from contents.".into());
    page_unlisted.list_in_contents = false;

    let mut page_blank = make_test_added_page(
        "blank-d",
        AddedPageKind::BlankLeaf,
        AddedPagePosition::AfterTitle,
        "Blank Leaf",
    );
    page_blank.list_in_contents = true;

    let settings = sess
        .set_typography(
            1,
            TypographyPatch {
                added_pages: Some(vec![
                    page_a.clone(),
                    page_b.clone(),
                    page_unlisted,
                    page_blank,
                ]),
                ..Default::default()
            },
        )
        .unwrap();

    // 1. Estimated toc_preview includes listed printing AddedPages and excludes unlisted/BlankLeaf.
    let est_added: Vec<&str> = settings
        .toc_preview
        .iter()
        .filter_map(|e| e.added_page_id.as_deref())
        .collect();
    assert_eq!(est_added, vec!["dedication-a", "colophon-b"]);

    // 2. Compiled toc_preview matches compiled special_pages, and two AddedPages sharing artwork
    //    report distinct ImageDiagnostic entries with distinct page numbers and added_page_id.
    let diag = sess.compile_and_inspect(1).unwrap();
    let compiled_settings = sess.get_volume_settings(1).unwrap();
    let comp_added: Vec<(&str, usize)> = compiled_settings
        .toc_preview
        .iter()
        .filter_map(|e| Some((e.added_page_id.as_deref()?, e.page)))
        .collect();
    assert_eq!(comp_added.len(), 2, "{comp_added:?}");
    assert_eq!(comp_added[0].0, "dedication-a");
    assert_eq!(comp_added[1].0, "colophon-b");
    assert!(comp_added[0].1 < comp_added[1].1);

    let art_diags: Vec<_> = diag
        .image_warnings
        .iter()
        .filter(|img| img.asset_id == art_id)
        .collect();
    assert_eq!(
        art_diags.len(),
        2,
        "expected 2 diagnostics for shared art: {art_diags:?}"
    );
    assert_eq!(art_diags[0].added_page_id.as_deref(), Some("dedication-a"));
    assert_eq!(art_diags[1].added_page_id.as_deref(), Some("colophon-b"));
    assert_eq!(art_diags[0].page, Some(comp_added[0].1));
    assert_eq!(art_diags[1].page, Some(comp_added[1].1));
    assert_ne!(art_diags[0].page, art_diags[1].page);

    // 3. AddedPage.name is scanned for missing glyphs against loaded fonts.
    page_a.name = "Dedication \u{4E2D}".into();
    sess.set_typography(
        1,
        TypographyPatch {
            added_pages: Some(vec![page_a]),
            ..Default::default()
        },
    )
    .unwrap();
    let glyph_diag = sess.compile_and_inspect(1).unwrap();
    assert!(
        glyph_diag
            .warnings
            .iter()
            .any(|w| w.contains("missing") || w.contains("U+4E2D")),
        "expected missing-glyph warning for CJK glyph in AddedPage.name: {:?}",
        glyph_diag.warnings
    );
}

#[test]
fn custom_asset_headroom_accounts_for_replacement_and_returns_project_archive_full() {
    use quire_core::error::ErrorCode;
    use quire_core::model::{AddedPageKind, AddedPagePosition, AssetId};

    let mut sess = common::make_session(make_flat_work(1, 50), false).unwrap();
    let tiny_png = image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 20, 30, 255]));
    let mut png_bytes = Vec::new();
    tiny_png
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    let art_id = sess
        .add_custom_asset("existing-art", "image/png", png_bytes)
        .unwrap();

    let mut page = make_test_added_page(
        "art-page",
        AddedPageKind::Dedication,
        AddedPagePosition::BeforeEnd,
        "Plate",
    );
    page.asset_id = Some(art_id.clone());
    sess.set_typography(
        1,
        TypographyPatch {
            added_pages: Some(vec![page]),
            ..Default::default()
        },
    )
    .unwrap();

    // Asset referenced by AddedPage must be included in referenced_custom_asset_ids.
    assert!(
        sess.project()
            .unwrap()
            .referenced_custom_asset_ids()
            .contains(&art_id)
    );

    // Exceeding the active runtime archive ceiling returns typed ErrorCode::ProjectArchiveFull.
    let runtime_cap = quire_core::policy::runtime_max_archive_total_bytes();
    let err = sess
        .check_custom_asset_headroom(&AssetId("new-huge".into()), runtime_cap + 1)
        .expect_err("over-cap asset must be rejected");
    assert_eq!(err.code(), ErrorCode::ProjectArchiveFull);
    assert!(matches!(err, SessionError::ProjectArchiveFull { .. }));

    // Replacing existing referenced asset subtracts its old bytes from headroom calculation.
    let err_same_cap = sess
        .check_custom_asset_headroom(&art_id, runtime_cap)
        .expect_err("still exceeds cap because project JSON + base bytes > 0");
    assert_eq!(err_same_cap.code(), ErrorCode::ProjectArchiveFull);
    sess.check_custom_asset_headroom(&art_id, 8192)
        .expect("small replacement must pass headroom check");
}

#[test]
fn prose_bearing_container_exclusions_and_splits_never_reexpand_children() {
    use quire_core::archive::{export_project_archive, import_project_archive};

    let make_intro_work = || {
        let ch1 = LiteraryNode {
            id: NodeId(2),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "First chapter prose.".into(),
            )])],
            children: Vec::new(),
        };
        let ch2 = LiteraryNode {
            id: NodeId(3),
            kind: NodeKind::Chapter,
            title: "Chapter 2".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Second chapter prose.".into(),
            )])],
            children: Vec::new(),
        };
        let part = LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Intro epigraph owned directly by Part I.".into(),
            )])],
            children: vec![ch1, ch2],
        };
        Work {
            metadata: WorkMetadata {
                title: "Prose Container Work".into(),
                ..Default::default()
            },
            tree: vec![part],
            next_node_id: Some(4),
            ..Default::default()
        }
    };

    // 1. Silent-undo regression: Volume [Part(with intro), ch1, ch2] -> exclude ch1 and ch2 ->
    //    leaves [Part(with intro)] ONLY; ch1 and ch2 STAY excluded across expand/validate/include.
    {
        let mut sess = common::make_session(make_intro_work(), false).unwrap();
        assert_eq!(
            sess.project().unwrap().volumes[0].node_ids,
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );
        sess.update_node(NodeId(2), None, None, Some(true)).unwrap();
        sess.update_node(NodeId(3), None, None, Some(true)).unwrap();

        let proj = sess.project().unwrap();
        assert_eq!(proj.volumes[0].node_ids, vec![NodeId(1)]);
        assert_eq!(
            proj.work()
                .unwrap()
                .expand_node_ids(&proj.volumes[0].node_ids)
                .unwrap(),
            vec![NodeId(1)],
            "prose-bearing container listed alone must NOT re-expand to excluded children"
        );
        assert_eq!(proj.included_leaf_ids(), vec![NodeId(1)]);
        proj.validate().expect("project remains valid");

        // Re-including ch1 restores only ch1; ch2 stays excluded.
        sess.update_node(NodeId(2), None, None, Some(false))
            .unwrap();
        assert_eq!(
            sess.project().unwrap().volumes[0].node_ids,
            vec![NodeId(1), NodeId(2)]
        );
        sess.project().unwrap().validate().unwrap();
    }

    // 2. Cross-volume save + .quire reload after excluding last child from Vol 1:
    //    Vol 1 [Part(with intro), ch1], Vol 2 [ch2] -> exclude ch1 -> Vol 1 [Part], Vol 2 [ch2]
    //    with ZERO overlap, valid Project::validate(), and clean .quire round-trip.
    {
        let mut sess = common::make_session(make_intro_work(), false).unwrap();
        sess.set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(2)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(3)],
                include_toc: None,
                toc: None,
            },
        ])
        .expect("initial split");

        sess.update_node(NodeId(2), None, None, Some(true)).unwrap();
        let proj = sess.project().unwrap();
        assert_eq!(proj.volumes[0].node_ids, vec![NodeId(1)]);
        assert_eq!(proj.volumes[1].node_ids, vec![NodeId(3)]);
        proj.validate()
            .expect("Vol 1 [Part(intro)] and Vol 2 [ch2] must have zero overlap");

        let archive = export_project_archive(proj).expect("export .quire archive");
        let reloaded = import_project_archive(&archive).expect("reload .quire archive");
        assert_eq!(reloaded.volumes[0].node_ids, vec![NodeId(1)]);
        assert_eq!(reloaded.volumes[1].node_ids, vec![NodeId(3)]);
        reloaded.validate().expect("reloaded project valid");
    }

    // 3. Explicit split right after Part intro: Vol 1 [Part(with intro)], Vol 2 [ch1, ch2].
    {
        let mut sess = common::make_session(make_intro_work(), false).unwrap();
        let est = sess
            .set_physical_splits(vec![
                PhysicalSplitSpec {
                    title: "Intro Vol".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(1)],
                    include_toc: None,
                    toc: None,
                },
                PhysicalSplitSpec {
                    title: "Chapters Vol".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(2), NodeId(3)],
                    include_toc: None,
                    toc: None,
                },
            ])
            .expect("splitting immediately after prose-bearing container must succeed");
        assert_eq!(est.len(), 2);
        assert_eq!(est[0].node_ids, vec![NodeId(1)]);
        assert_eq!(est[1].node_ids, vec![NodeId(2), NodeId(3)]);
        sess.project().unwrap().validate().unwrap();
    }

    // 4. Pure empty container still expands to all descendant content nodes, while toggling
    //    exclude on an empty container is rejected and toggling on a prose-bearing container
    //    excludes/re-includes only its intro prose cleanly.
    {
        let mut work = make_intro_work();
        let part = work.tree.remove(0);
        work.tree.push(LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Book,
            title: "Outer Empty Book".into(),
            blocks: Vec::new(),
            children: vec![part],
        });
        work.next_node_id = Some(11);

        assert_eq!(
            work.expand_node_ids(&[NodeId(10)]).unwrap(),
            vec![NodeId(1), NodeId(2), NodeId(3)],
            "pure empty container must still expand to all descendant content nodes"
        );
        assert_eq!(
            work.expand_node_ids(&[NodeId(1)]).unwrap(),
            vec![NodeId(1)],
            "prose-bearing container alone must expand to itself only"
        );

        let mut sess = common::make_session(work, false).unwrap();
        sess.set_physical_splits(vec![PhysicalSplitSpec {
            title: "All".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(10)],
            include_toc: None,
            toc: None,
        }])
        .expect("empty container split expands cleanly");
        assert_eq!(
            sess.project().unwrap().volumes[0].node_ids,
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );

        let empty_err = sess
            .update_node(NodeId(10), None, None, Some(true))
            .expect_err("empty container toggle must be rejected");
        assert!(empty_err.to_string().contains("empty container"));
        sess.project().unwrap().validate().unwrap();

        // Toggling exclude on prose-bearing container excludes only its intro prose cleanly.
        assert_eq!(sess.inspect_structure(0, 1).unwrap().excluded_node_count, 0);
        sess.update_node(NodeId(1), None, None, Some(true)).unwrap();
        assert_eq!(sess.inspect_structure(0, 1).unwrap().excluded_node_count, 1);
        assert_eq!(
            sess.project().unwrap().volumes[0].node_ids,
            vec![NodeId(2), NodeId(3)]
        );
        sess.project().unwrap().validate().unwrap();

        sess.update_node(NodeId(1), None, None, Some(false))
            .unwrap();
        assert_eq!(
            sess.project().unwrap().volumes[0].node_ids,
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );
        sess.project().unwrap().validate().unwrap();
    }
}

#[test]
fn cargo_lock_single_version_for_font_crates() {
    const FONT_CRATES: [&str; 4] = ["skrifa", "read-fonts", "ttf-parser", "subsetter"];
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../Cargo.lock"))
        .expect("read workspace Cargo.lock");
    let field = |block: &str, key: &str| {
        block.lines().find_map(|line| {
            line.trim()
                .strip_prefix(key)?
                .trim_start()
                .strip_prefix("= \"")?
                .strip_suffix('"')
                .map(str::to_owned)
        })
    };
    let mut versions: std::collections::BTreeMap<&str, Vec<String>> =
        FONT_CRATES.iter().map(|&name| (name, Vec::new())).collect();
    for block in lock.split("[[package]]").skip(1) {
        let (Some(name), Some(version)) = (field(block, "name"), field(block, "version")) else {
            continue;
        };
        if let Some(found) = versions.get_mut(name.as_str()) {
            found.push(version);
        }
    }
    let non_single: Vec<_> = versions.iter().filter(|(_, v)| v.len() != 1).collect();
    assert!(
        non_single.is_empty(),
        "each font parsing crate must appear once in Cargo.lock so every font check agrees; \
         Cargo.lock has: {versions:?}"
    );
}

/// Names of `const` items or `as` aliases declared in literal-free code.
fn declared_consts_or_aliases(code: &str) -> Vec<(&'static str, String)> {
    let words: Vec<&str> = code
        .split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(2)
        .filter_map(|pair| match pair[0] {
            "const" => Some(("const", pair[1].to_string())),
            "as" => Some(("alias", pair[1].to_string())),
            _ => None,
        })
        .collect()
}

#[test]
fn safety_policy_constants_single_source() {
    use quire_core::testkit::{collect_prod_rs_files, lex_rust_production};

    // Former local names count too, so a renamed duplicate or re-export alias cannot slip back in.
    const POLICY_NAMES: &[&str] = &[
        "MAX_TITLE_CHARS",
        "MAX_TABLE_COLUMNS",
        "MAX_FOOTNOTE_DEFS",
        "MAX_NOTE_DEFS",
        "MAX_NESTING_DEPTH",
        "MAX_XML_DEPTH",
        "MAX_ANCESTOR_DEPTH",
        "MAX_HTML_VALIDATION_DEPTH",
        "MAX_SAFE_FILENAME_LEN",
        "MAX_FONT_BASENAME_LEN",
        "MAX_STEM_LEN",
        "MAX_ARCHIVE_ENTRY_BYTES",
        "MAX_ARCHIVE_TOTAL_BYTES",
        "MAX_IMPORT_ENTRY_BYTES",
        "MAX_IMPORT_TOTAL_BYTES",
        "MAX_TTC_FACES",
        "MAX_COLR_GLYPH_PAINTS",
        "MAX_COLR_TOTAL_PAINTS",
        "MAX_COLR_PAINT_VISITS",
        "MAX_REPLACE_REVIEW_ROWS",
        "MAX_IMPORT_NODES",
        "MAX_SPLIT_CANDIDATES",
        "MAX_SPLIT_PATTERN_CHARS",
        "MAX_REGEX_COMPILED_BYTES",
        "MAX_REGEX_DFA_BYTES",
        "MAX_MARKUP_BYTES",
        "MAX_PREVIEW_CHANGES",
        "MAX_PREVIEW_BYTES",
        "MAX_COUNTED_TITLE_BYTES",
        "DEFAULT_SPLIT_MAX_CHARS",
        "SINGLE_CHAPTER_SPLIT_HINT_MIN_WORDS",
    ];

    let crates_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let policy = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/policy.rs");
    let mut files = Vec::new();
    for krate in std::fs::read_dir(&crates_dir).expect("read crates dir") {
        let src = krate.expect("crate entry").path().join("src");
        if src.is_dir() {
            collect_prod_rs_files(&src, &mut files);
        }
    }
    assert!(files.len() > 50, "scanned only {} files", files.len());

    let policy_src = std::fs::read_to_string(&policy).expect("read policy.rs");
    let (policy_code, _) = lex_rust_production(&policy_src);
    let policy_consts: Vec<String> = declared_consts_or_aliases(&policy_code)
        .into_iter()
        .filter(|(kind, _)| *kind == "const")
        .map(|(_, name)| name)
        .collect();
    let mut duplicates = Vec::new();
    for path in files
        .iter()
        .filter(|p| !p.ends_with("quire-core/src/policy.rs"))
    {
        let src = std::fs::read_to_string(path).expect("read source");
        let (code, _) = lex_rust_production(&src);
        for (kind, name) in declared_consts_or_aliases(&code) {
            if POLICY_NAMES.contains(&name.as_str()) {
                let rel = path.strip_prefix(&crates_dir).unwrap_or(path);
                duplicates.push(format!("crates/{}: {kind} {name}", rel.display()));
            }
        }
    }
    assert!(
        duplicates.is_empty(),
        "hard safety limits live only in quire-core/src/policy.rs; import them from there:\n{}",
        duplicates.join("\n")
    );
    for name in [
        "MAX_TITLE_CHARS",
        "MAX_TABLE_COLUMNS",
        "MAX_FOOTNOTE_DEFS",
        "MAX_NESTING_DEPTH",
        "MAX_SAFE_FILENAME_LEN",
        "MAX_ARCHIVE_ENTRY_BYTES",
        "MAX_ARCHIVE_TOTAL_BYTES",
        "MAX_TTC_FACES",
        "MAX_COLR_GLYPH_PAINTS",
        "MAX_COLR_TOTAL_PAINTS",
        "MAX_REPLACE_REVIEW_ROWS",
        "MAX_IMPORT_NODES",
        "MAX_SPLIT_CANDIDATES",
        "MAX_SPLIT_PATTERN_CHARS",
        "MAX_REGEX_COMPILED_BYTES",
        "MAX_REGEX_DFA_BYTES",
        "MAX_MARKUP_BYTES",
        "MAX_PREVIEW_CHANGES",
        "MAX_PREVIEW_BYTES",
        "MAX_COUNTED_TITLE_BYTES",
        "DEFAULT_SPLIT_MAX_CHARS",
        "SINGLE_CHAPTER_SPLIT_HINT_MIN_WORDS",
    ] {
        assert!(
            policy_consts.iter().any(|c| c == name),
            "policy.rs must declare {name}"
        );
    }
}

fn project_structure_snapshot(session: &QuireSession) -> serde_json::Value {
    let proj = session.project().unwrap();
    let work = proj.work().unwrap();
    serde_json::json!({
        "tree": work.tree,
        "volumes": proj.volumes,
        "image_overrides": proj.image_overrides,
    })
}

#[test]
fn pdf_projects_reject_merge_with_previous_split_at_and_chapter_break_search() {
    use quire_core::error::ErrorCode;
    use quire_core::impose::{ImpositionSpec, generate_calibration_sheet_pdf};

    let pdf_bytes = generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    let mut pdf_session = QuireSession::new();
    pdf_session
        .import_pdf(Some("sample.pdf"), pdf_bytes)
        .expect("import pdf");
    for wire in [
        r#"{"split_paragraph":{"node_id":1,"block_index":0,"char_offset":3}}"#,
        r#"{"join_paragraph":{"node_id":1,"block_index":1}}"#,
        r#"{"move_figure":{"node_id":1,"block_index":1,"direction":"up"}}"#,
    ] {
        let err = pdf_session
            .execute(serde_json::from_str(wire).unwrap())
            .err()
            .unwrap();
        assert_eq!(err.code(), ErrorCode::UnsupportedForPdf);
    }
    let pdf_merge_err = pdf_session
        .merge_literary_with_previous(NodeId(1))
        .expect_err("PDF merge must fail");
    assert_eq!(pdf_merge_err.code(), ErrorCode::UnsupportedForPdf);
    let pdf_split_err = pdf_session
        .split_literary_at(&[SplitPoint::title(NodeId(1), 0)], None)
        .expect_err("PDF split must fail");
    assert_eq!(pdf_split_err.code(), ErrorCode::UnsupportedForPdf);
    let pdf_find_err = pdf_session
        .execute(CoreCommand::FindChapterBreaks(
            serde_json::from_value(serde_json::json!({"rule": "chapter_label"})).unwrap(),
        ))
        .err()
        .expect("PDF chapter break search must fail");
    assert_eq!(pdf_find_err.code(), ErrorCode::UnsupportedForPdf);
    assert_eq!(pdf_session.undo_depth(), 0);
}

#[test]
fn merge_with_previous_and_split_at_seeded_state_machine() {
    use quire_core::command::{CoreCommand, CoreOutput, OrganizeLiteraryCommand};
    use quire_core::error::ErrorCode;
    use quire_core::testkit::run_seeded;

    run_seeded("merge_split_state_machine", 48, |seed, rng| {
        let mut tree = Vec::new();
        let mut next_id = 1u32;
        let group_count = 1 + rng.range(3);
        let with_parts = rng.bool_pct(40);
        for g in 0..group_count {
            let chap_count = 2 + rng.range(3);
            let mut chaps = Vec::with_capacity(chap_count);
            for c in 0..chap_count {
                let id = NodeId(next_id);
                next_id += 1;
                let title = if rng.bool_pct(30) {
                    String::new()
                } else {
                    format!("Ch {g}.{c}")
                };
                let mut blocks = vec![Block::paragraph(vec![Inline::Text(format!(
                    "Lead {seed:x} {g} {c}."
                ))])];
                if rng.bool_pct(75) {
                    blocks.push(Block::heading(
                        2,
                        vec![Inline::Text(format!("Sub {g}.{c}"))],
                    ));
                    blocks.push(Block::paragraph(vec![Inline::Text(format!(
                        "Tail {seed:x} {g} {c}."
                    ))]));
                }
                chaps.push(LiteraryNode {
                    id,
                    kind: NodeKind::Chapter,
                    title,
                    blocks,
                    children: Vec::new(),
                });
            }
            if with_parts {
                let pid = NodeId(next_id);
                next_id += 1;
                tree.push(LiteraryNode {
                    id: pid,
                    kind: NodeKind::Part,
                    title: format!("Part {}", g + 1),
                    blocks: Vec::new(),
                    children: chaps,
                });
            } else {
                tree.extend(chaps);
            }
        }

        let work = Work {
            metadata: WorkMetadata {
                title: "Boundary Machine".into(),
                ..Default::default()
            },
            tree,
            assets: AssetStore::default(),
            next_node_id: Some(next_id),
            ..Default::default()
        };
        let mut session = common::make_session(work, false).unwrap();

        // Partition leaves into 2 physical volumes when >= 3 leaves exist to test split safety.
        let leaves: Vec<NodeId> = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .collect();
        if leaves.len() >= 3 {
            let cut = 1 + rng.range(leaves.len() - 1);
            session
                .set_physical_splits(vec![
                    PhysicalSplitSpec {
                        title: "Vol I".into(),
                        subtitle: None,
                        author_line: None,
                        node_ids: leaves[..cut].to_vec(),
                        include_toc: None,
                        toc: None,
                    },
                    PhysicalSplitSpec {
                        title: "Vol II".into(),
                        subtitle: None,
                        author_line: None,
                        node_ids: leaves[cut..].to_vec(),
                        include_toc: None,
                        toc: None,
                    },
                ])
                .expect("setup 2 volumes");
        }

        // Attach a keep_with_next_blocks entry on the first leaf with >= 3 blocks.
        if let Some(target_leaf) = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .find(|n| n.blocks.len() >= 3)
            .map(|n| n.id)
        {
            let vol_id = session
                .project()
                .unwrap()
                .volumes
                .iter()
                .find(|v| v.node_ids.contains(&target_leaf))
                .map_or(1, |v| v.id);
            let mut kwn = std::collections::BTreeMap::new();
            kwn.insert(target_leaf, Some(vec![2usize]));
            session
                .set_typography(
                    vol_id,
                    TypographyPatch {
                        keep_with_next_blocks: kwn,
                        ..Default::default()
                    },
                )
                .expect("set keep_with_next");
        }

        // Error invariants: non-heading split and first-leaf merge fail without pushing undo.
        let undo_before_errs = session.undo_depth();
        let proj_before_errs = project_structure_snapshot(&session);
        let first_leaf = leaves[0];
        let err_first = session
            .merge_literary_with_previous(first_leaf)
            .expect_err("first leaf cannot merge with previous");
        assert_eq!(err_first.code(), ErrorCode::InvalidInput);
        let kept_opening = SplitPoint {
            node_id: first_leaf,
            block_index: 0,
            keep_block: true,
        };
        let err_para = session
            .split_literary_at(&[kept_opening], None)
            .expect_err("a chapter's opening block cannot start a new chapter");
        assert_eq!(err_para.code(), ErrorCode::InvalidInput);
        assert_eq!(session.undo_depth(), undo_before_errs);
        assert_eq!(project_structure_snapshot(&session), proj_before_errs);

        // Find a leaf with a heading block at index 1 and verify Split -> Undo == exact original,
        // Redo == post-split, and MergeWithPrevious(SplitAt) preserves all blocks & validates.
        let splittable = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .find_map(|n| {
                n.blocks
                    .iter()
                    .enumerate()
                    .find(|&(i, b)| i > 0 && matches!(b, Block::Heading { .. }))
                    .map(|(idx, _)| (n.id, idx, n.blocks.clone()))
            });
        if let Some((nid, heading_idx, orig_blocks)) = splittable {
            let before_split = project_structure_snapshot(&session);
            let split_at = |dry_run| {
                CoreCommand::OrganizeLiterary(OrganizeLiteraryCommand::SplitAt(
                    quire_core::command::SplitAtArgs {
                        points: vec![SplitPoint::title(nid, heading_idx)],
                        expected_state_version: None,
                        dry_run,
                    },
                ))
            };
            // A dry run changes nothing and reports exactly the chapters the split makes.
            let depth = session.undo_depth();
            let CoreOutput::LiterarySplit(preview) = session
                .execute(split_at(true))
                .expect("preview split at heading")
            else {
                panic!("expected LiterarySplit");
            };
            assert_eq!(project_structure_snapshot(&session), before_split);
            assert_eq!(session.undo_depth(), depth);
            assert_eq!(preview.state_version, session.state_version());
            let CoreOutput::LiterarySplit(split_rep) =
                session.execute(split_at(false)).expect("split at heading")
            else {
                panic!("expected LiterarySplit");
            };
            assert_eq!(
                (&preview.chapters, &preview.created_node_ids),
                (&split_rep.chapters, &split_rep.created_node_ids)
            );
            let created_node_id = split_rep.created_node_ids[0];
            session
                .project()
                .unwrap()
                .validate()
                .expect("post-split project must validate");
            let after_split = project_structure_snapshot(&session);

            // Undo restores exact pre-split project; Redo restores exact post-split project.
            session.undo().expect("undo split");
            assert_eq!(project_structure_snapshot(&session), before_split);
            session.redo().expect("redo split");
            assert_eq!(project_structure_snapshot(&session), after_split);

            // Merging the newly split chapter back into its predecessor preserves every block.
            let CoreOutput::LiteraryMerged(merge_rep) = session
                .execute(CoreCommand::OrganizeLiterary(
                    OrganizeLiteraryCommand::MergeWithPrevious {
                        node_id: created_node_id,
                    },
                ))
                .expect("merge split chapter back into predecessor")
            else {
                panic!("expected LiteraryMerged");
            };
            assert_eq!(merge_rep.target_node_id, nid);
            session
                .project()
                .unwrap()
                .validate()
                .expect("post-merge project must validate");
            assert_eq!(
                session
                    .project()
                    .unwrap()
                    .work()
                    .unwrap()
                    .find_node(nid)
                    .unwrap()
                    .blocks,
                orig_blocks,
                "MergeWithPrevious(SplitAt) must conserve blocks losslessly"
            );

            // Undo of merge restores exact post-split project.
            session.undo().expect("undo merge");
            assert_eq!(project_structure_snapshot(&session), after_split);
        }

        // Test merging a later leaf: succeeds within the same physical book and refuses cleanly
        // without mutating state when crossing a physical book boundary.
        let current_leaves: Vec<NodeId> = session
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes()
            .into_iter()
            .map(|n| n.id)
            .collect();
        let find_prev_leaf = |tree: &[LiteraryNode], target: NodeId| -> Option<NodeId> {
            fn walk(nodes: &[LiteraryNode], target: NodeId) -> Option<NodeId> {
                if let Some(pos) = nodes.iter().position(|n| n.id == target) {
                    return (pos > 0
                        && nodes[pos].children.is_empty()
                        && nodes[pos - 1].children.is_empty())
                    .then_some(nodes[pos - 1].id);
                }
                nodes.iter().find_map(|n| walk(&n.children, target))
            }
            walk(tree, target)
        };
        if let Some((merge_cand, prev_cand)) = current_leaves.iter().rev().find_map(|&id| {
            find_prev_leaf(&session.project().unwrap().work().unwrap().tree, id)
                .map(|prev| (id, prev))
        }) {
            let owner_of = |nid: NodeId| {
                session
                    .project()
                    .unwrap()
                    .volumes
                    .iter()
                    .find(|v| v.node_ids.contains(&nid))
                    .map(|v| v.id)
            };
            let same_vol = owner_of(merge_cand) == owner_of(prev_cand);
            let before_merge = project_structure_snapshot(&session);
            let undo_before = session.undo_depth();
            if same_vol {
                session
                    .merge_literary_with_previous(merge_cand)
                    .expect("same-volume leaf merge succeeds");
                session
                    .project()
                    .unwrap()
                    .validate()
                    .expect("project must validate after tail merge");
                session.undo().expect("undo tail merge");
                assert_eq!(project_structure_snapshot(&session), before_merge);
            } else {
                let err = session
                    .merge_literary_with_previous(merge_cand)
                    .expect_err("cross-volume leaf merge must be refused");
                assert_eq!(err.code(), ErrorCode::InvalidInput);
                assert_eq!(session.undo_depth(), undo_before);
                assert_eq!(project_structure_snapshot(&session), before_merge);
            }
        }
    });
}

#[test]
fn an_opening_heading_retitles_without_an_empty_chapter_and_caption_overrides_follow_splits() {
    let mut img_assets = AssetStore::default();
    let img_id = img_assets.insert(
        "plate.svg",
        "image/svg+xml",
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#.to_vec(),
    );
    let untitled_work = Work {
        metadata: WorkMetadata {
            title: "Untitled Split Guard".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: String::new(),
            blocks: vec![
                Block::heading(2, vec![Inline::Text("First Heading".into())]),
                Block::paragraph(vec![Inline::Text("Body prose.".into())]),
                Block::heading(2, vec![Inline::Text("Second Heading".into())]),
                Block::Image {
                    asset_id: img_id.clone(),
                    alt: "Plate".into(),
                    caption: Some("Initial".into()),
                },
            ],
            children: Vec::new(),
        }],
        assets: img_assets,
        ..Default::default()
    };
    let mut guard_session = common::make_session(untitled_work, false).unwrap();
    let retitled = guard_session
        .split_literary_at(&[SplitPoint::title(NodeId(1), 0)], None)
        .expect("an opening heading retitles its chapter");
    assert_eq!((retitled.nodes_created, retitled.nodes_retitled), (0, 1));
    let tree = &guard_session.project().unwrap().work().unwrap().tree;
    assert_eq!(tree.len(), 1, "no empty chapter is left before the heading");
    assert_eq!(tree[0].title, "First Heading");
    assert_eq!(tree[0].blocks[0].plain_text(), "Body prose.");
    guard_session.undo().expect("undo retitle");
    assert_eq!(guard_session.undo_depth(), 0);

    let mut occ = std::collections::BTreeMap::new();
    occ.insert("1:3".to_string(), Some("Moved Plate".to_string()));
    guard_session
        .configure_image(
            img_id.clone(),
            ImageSpecPatch {
                occurrence_caption_overrides: Some(Some(occ)),
                ..Default::default()
            },
        )
        .expect("configure occurrence caption override");
    let split_rep = guard_session
        .split_literary_at(&[SplitPoint::title(NodeId(1), 2)], None)
        .expect("split at second heading");
    let split_id = split_rep.created_node_ids[0];
    assert_eq!(split_rep.chapters[1].title, "Second Heading");
    let after_split_occ = &guard_session
        .project()
        .unwrap()
        .image_overrides
        .get(&img_id)
        .unwrap()
        .occurrence_caption_overrides;
    assert_eq!(
        after_split_occ
            .get(&format!("{}:0", split_id.0))
            .map(String::as_str),
        Some("Moved Plate"),
        "image occurrence override must follow block to split chapter index 0: {after_split_occ:?}"
    );
    let merged_back = guard_session
        .merge_literary_with_previous(split_id)
        .expect("merge back into chapter 1");
    assert_eq!(merged_back.target_node_id, NodeId(1));
    let after_merge_occ = &guard_session
        .project()
        .unwrap()
        .image_overrides
        .get(&img_id)
        .unwrap()
        .occurrence_caption_overrides;
    assert_eq!(
        after_merge_occ.get("1:3").map(String::as_str),
        Some("Moved Plate"),
        "image occurrence override must remap back to 1:3 after merge: {after_merge_occ:?}"
    );
}

#[test]
fn merge_with_previous_enforces_inclusion_symmetry_and_cross_volume_boundary() {
    use quire_core::error::ErrorCode;

    // 1. Inclusion symmetry: merging included with excluded is refused without mutating state,
    //    while merging two excluded siblings succeeds, and `can_merge_with_previous` matches.
    let mut excl_session = common::make_session(make_flat_work(3, 50), false).unwrap();
    excl_session
        .update_node(NodeId(1), None, None, Some(true))
        .expect("exclude chapter 1");
    let report = excl_session.inspect_structure(0, 10).unwrap();
    assert!(!report.tree[1].can_merge_with_previous);
    assert!(report.tree[2].can_merge_with_previous);
    let windowed = excl_session.inspect_structure(2, 10).unwrap();
    assert_eq!(windowed.tree.len(), 1);
    assert!(windowed.tree[0].can_merge_with_previous);
    let undo_depth = excl_session.undo_depth();
    let excl_err = excl_session
        .merge_literary_with_previous(NodeId(2))
        .expect_err("merging included ch2 into excluded ch1 must fail");
    assert_eq!(excl_err.code(), ErrorCode::InvalidInput);
    assert_eq!(excl_session.undo_depth(), undo_depth);
    excl_session
        .update_node(NodeId(2), None, None, Some(true))
        .expect("exclude chapter 2");
    assert!(excl_session.inspect_structure(0, 10).unwrap().tree[1].can_merge_with_previous);
    excl_session
        .merge_literary_with_previous(NodeId(2))
        .expect("merging two excluded siblings succeeds");

    // 2. Physical book boundary: merging the first chapter of Book 2 silently into Book 1 is
    //    refused cleanly (whether Book 2 has one chapter or several), and `can_merge_with_previous`
    //    is false on Book 2's opening chapter while remaining true for Book 2's second chapter.
    let mut multi_vol_sess = common::make_session(make_flat_work(3, 50), false).unwrap();
    multi_vol_sess
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Book 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Book 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2), NodeId(3)],
                include_toc: None,
                toc: None,
            },
        ])
        .expect("split into two physical books");
    let split_report = multi_vol_sess.inspect_structure(0, 10).unwrap();
    assert!(!split_report.tree[0].can_merge_with_previous);
    assert!(
        !split_report.tree[1].can_merge_with_previous,
        "first chapter of Book 2 must advertise can_merge_with_previous=false"
    );
    assert!(
        split_report.tree[2].can_merge_with_previous,
        "second chapter of Book 2 can merge into first chapter of Book 2"
    );

    let before_cross = project_structure_snapshot(&multi_vol_sess);
    let undo_before = multi_vol_sess.undo_depth();
    let cross_err = multi_vol_sess
        .merge_literary_with_previous(NodeId(2))
        .expect_err("merging first chapter of Book 2 into Book 1 must be refused");
    assert_eq!(cross_err.code(), ErrorCode::InvalidInput);
    assert!(
        cross_err.to_string().contains("physical book"),
        "expected clear cross-volume error, got: {cross_err}"
    );
    assert_eq!(multi_vol_sess.undo_depth(), undo_before);
    assert_eq!(project_structure_snapshot(&multi_vol_sess), before_cross);
    assert_eq!(multi_vol_sess.project().unwrap().volumes.len(), 2);

    // Merging Chapter 3 into Chapter 2 inside Book 2 still succeeds cleanly.
    let inside_vol2 = multi_vol_sess
        .merge_literary_with_previous(NodeId(3))
        .expect("same-volume merge inside Book 2 succeeds");
    assert_eq!(inside_vol2.target_node_id, NodeId(2));
    assert_eq!(inside_vol2.removed_volume_id, None);
    assert_eq!(multi_vol_sess.project().unwrap().volumes.len(), 2);
}

#[test]
fn readable_block_exposes_split_chapter_availability_and_typed_unavailable_reason() {
    use quire_core::edit::SplitChapterUnavailableReason;
    use quire_core::error::ErrorCode;

    let mut split_guard_work = Work::default();
    split_guard_work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::Chapter,
        title: String::new(),
        blocks: vec![
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("First Heading".into())],
                align: None,
            },
            Block::Paragraph {
                content: vec![Inline::Text("Body paragraph.".into())],
                align: None,
            },
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("Second Heading".into())],
                align: None,
            },
            Block::Heading {
                level: 2,
                content: vec![Inline::Text(
                    "X".repeat(quire_core::policy::MAX_TITLE_CHARS + 5),
                )],
                align: None,
            },
            Block::Heading {
                level: 2,
                content: vec![Inline::Text("   ".into())],
                align: None,
            },
        ],
        children: vec![],
    });
    let mut split_guard_sess = common::make_session(split_guard_work, false).unwrap();
    let view = split_guard_sess.read_chapter(NodeId(1), 0, 10).unwrap();
    assert_eq!(
        view.blocks
            .iter()
            .map(|b| b.can_split_chapter)
            .collect::<Vec<_>>(),
        vec![true, true, true, false, false]
    );
    assert_eq!(
        view.blocks
            .iter()
            .map(|b| b.split_chapter_unavailable_reason)
            .collect::<Vec<_>>(),
        vec![
            None,
            None,
            None,
            Some(SplitChapterUnavailableReason::TitleTooLong),
            Some(SplitChapterUnavailableReason::EmptyChapter),
        ]
    );

    let next_before = split_guard_sess
        .project()
        .unwrap()
        .work()
        .unwrap()
        .next_node_id;
    let overlong_err = split_guard_sess
        .split_literary_at(&[SplitPoint::title(NodeId(1), 3)], None)
        .expect_err("heading exceeding MAX_TITLE_CHARS must be rejected rather than truncated");
    assert_eq!(overlong_err.code(), ErrorCode::InvalidInput);
    assert_eq!(
        split_guard_sess
            .project()
            .unwrap()
            .work()
            .unwrap()
            .next_node_id,
        next_before,
        "failed split must not mutate work.next_node_id"
    );
}

#[test]
fn undo_restores_merged_node_kinds_and_a_manual_split_inherits_the_split_node_kind() {
    let work = Work {
        metadata: WorkMetadata {
            title: "Kind And Untitled Recovery".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::FrontMatter,
                title: "Preface".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Preface body.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "Appendix A".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Appendix body.".into(),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Chapter,
                title: String::new(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Untitled chapter prose.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    let mut sess = common::make_session(work, false).unwrap();

    // 1. Merge BackMatter (2) into FrontMatter (1), then merge untitled Chapter (3) into (1).
    sess.merge_literary_with_previous(NodeId(2))
        .expect("merge BackMatter into FrontMatter");
    sess.merge_literary_with_previous(NodeId(3))
        .expect("merge untitled Chapter into FrontMatter");

    let view = sess.read_chapter(NodeId(1), 0, 20).unwrap();
    // Blocks: [0] Preface body, [1] H2 "Appendix A", [2] Appendix body, [3] empty H2, [4] Untitled prose.
    assert_eq!(view.blocks.len(), 5);
    assert!(view.blocks[1].can_split_chapter);
    assert!(
        view.blocks[3].can_split_chapter,
        "merged untitled chapter separator heading must be splittable"
    );

    // 2. Undo restores each merged node with its exact original kind, title, and blocks.
    let merged = serde_json::to_value(&sess.project().unwrap().work().unwrap().tree).unwrap();
    sess.undo().expect("undo untitled merge");
    sess.undo().expect("undo appendix merge");
    let tree = &sess.project().unwrap().work().unwrap().tree;
    let kinds: Vec<_> = tree
        .iter()
        .map(|n| (n.id, n.kind, n.title.as_str()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            (NodeId(1), NodeKind::FrontMatter, "Preface"),
            (NodeId(2), NodeKind::BackMatter, "Appendix A"),
            (NodeId(3), NodeKind::Chapter, ""),
        ]
    );
    assert_eq!(tree[2].blocks[0].plain_text(), "Untitled chapter prose.");
    sess.redo().expect("redo appendix merge");
    sess.redo().expect("redo untitled merge");
    assert_eq!(
        serde_json::to_value(&sess.project().unwrap().work().unwrap().tree).unwrap(),
        merged
    );

    // 3. A manual split is a new edit: the new chapter takes the split node's leaf kind and the
    //    empty separator heading still recovers an untitled chapter.
    let split_untitled = sess
        .split_literary_at(&[SplitPoint::title(NodeId(1), 3)], None)
        .expect("split back untitled chapter");
    assert_eq!(split_untitled.chapters[1].title, "");
    let split_appendix = sess
        .split_literary_at(&[SplitPoint::title(NodeId(1), 1)], None)
        .expect("split back appendix");
    assert_eq!(split_appendix.chapters[1].title, "Appendix A");
    let work = sess.project().unwrap().work().unwrap();
    for created in [
        split_untitled.created_node_ids[0],
        split_appendix.created_node_ids[0],
    ] {
        assert_eq!(work.find_node(created).unwrap().kind, NodeKind::FrontMatter);
    }
    assert_eq!(
        work.find_node(split_untitled.created_node_ids[0])
            .unwrap()
            .blocks[0]
            .plain_text(),
        "Untitled chapter prose."
    );
}

#[test]
fn untitled_front_matter_and_chapter_resolved_titles_use_independent_ordinals() {
    let mut matter_work = Work::default();
    matter_work.tree.push(LiteraryNode {
        id: NodeId(1),
        kind: NodeKind::FrontMatter,
        title: String::new(),
        blocks: vec![],
        children: vec![],
    });
    matter_work.tree.push(LiteraryNode {
        id: NodeId(2),
        kind: NodeKind::Chapter,
        title: String::new(),
        blocks: vec![],
        children: vec![],
    });
    let resolved = matter_work.resolved_titles();
    assert_eq!(
        resolved.get(&NodeId(1)).map(String::as_str),
        Some("Section 1")
    );
    assert_eq!(
        resolved.get(&NodeId(2)).map(String::as_str),
        Some("Chapter 1")
    );
}

#[test]
fn rejected_replacements_distinguish_wrong_source_from_expired_review() {
    use quire_core::error::{ErrorCode, ErrorReason};
    use quire_core::importer::ImporterRegistry;
    use quire_core::session::ApplyReplaceManuscriptArgs;

    let registry = ImporterRegistry::new().with_builtin_text_importers();
    let mut session = common::make_session(make_flat_work(3, 20), false).unwrap();
    let version = session.state_version();
    for (name, bytes) in [
        ("source.pdf", b"%PDF-1.7\n".to_vec()),
        ("source.quire", session.export_project_archive().unwrap()),
    ] {
        let stage = session
            .stage_replace_manuscript(
                &registry,
                Some("fresh.md"),
                b"# New chapter\n\nNew text.".to_vec(),
                Default::default(),
            )
            .unwrap();
        let apply = |id: &str, digest: &str| ApplyReplaceManuscriptArgs {
            stage_id: id.into(),
            expected_state_version: version,
            source_digest: digest.into(),
        };
        for args in [
            apply("other", &stage.source_digest),
            apply(&stage.stage_id, "other"),
        ] {
            let err = session
                .apply_replace_manuscript(args)
                .unwrap_err()
                .to_structured();
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert_eq!(err.reason, Some(ErrorReason::ReplacementExpired));
        }
        let err = session
            .stage_replace_manuscript(&registry, Some(name), bytes, Default::default())
            .unwrap_err()
            .to_structured();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(err.reason, Some(ErrorReason::ReplacePdfOrQuire));
        let err = session
            .apply_replace_manuscript(apply(&stage.stage_id, &stage.source_digest))
            .unwrap_err()
            .to_structured();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(err.reason, Some(ErrorReason::ReplacementExpired));
        assert_eq!(session.state_version(), version);
    }
}

#[test]
fn replace_source_preserves_untitled_exclusions_and_containers_and_append_clears_decision() {
    let reg = quire_core::importer::ImporterRegistry::new()
        .with_importer(quire_core::importer::MarkdownImporter);
    let mut rep_sess = quire_core::session::QuireSession::new();
    let initial_md = b"# \n\nDistinct opening alpha prose.\n\n# \n\nDistinct opening beta prose.\n";
    let init_report = rep_sess
        .import_with_registry(&reg, Some("book.md"), initial_md.to_vec())
        .expect("import untitled manuscript");
    assert!(init_report.structure_decision.is_some());
    let beta_id = init_report.tree[1].id;
    rep_sess
        .update_node(beta_id, None, None, Some(true))
        .expect("exclude second untitled chapter");
    let updated_md = b"# \n\nDistinct opening alpha prose.\n\n# \n\nDistinct opening beta prose.\n\n# Added\n\nNew gamma prose.\n";
    let stage = rep_sess
        .stage_replace_manuscript(
            &reg,
            Some("book.md"),
            updated_md.to_vec(),
            quire_core::session::ReplaceManuscriptStageOptions::default(),
        )
        .expect("stage replace with inserted chapter");
    assert_eq!(stage.matched_chapters, 2);
    assert_eq!(stage.removed_chapters.len(), 0);
    assert_eq!(stage.added_chapters, vec!["Added".to_string()]);
    rep_sess
        .apply_replace_manuscript(quire_core::session::ApplyReplaceManuscriptArgs {
            stage_id: stage.stage_id,
            expected_state_version: stage.state_version,
            source_digest: stage.source_digest,
        })
        .expect("apply replace");
    let after_replace = rep_sess.inspect_structure(0, 10).unwrap();
    let included: Vec<NodeId> = after_replace.volumes[0].node_ids.clone();
    assert!(
        !included.contains(&after_replace.tree[1].id),
        "excluded untitled beta chapter must stay excluded after inserting a third chapter"
    );

    let after_append = rep_sess
        .append_manuscript_with_registry(
            &reg,
            Some("extra.md"),
            b"# Extra\n\nAppended prose.\n".to_vec(),
            quire_core::importer::AppendOptions::default(),
        )
        .expect("append manuscript");
    assert!(
        after_append.structure_decision.is_none(),
        "append_manuscript must clear stale single-import structure_decision"
    );

    // Identity invariant on Replace Source: untitled Parts and untitled Chapters retain their
    // container identity, divider artwork, and exclusions across both byte-identical and
    // count-changing re-imports (zero `lost_containers`).
    let mut part_sess = quire_core::session::QuireSession::new();
    let untitled_parts_md = concat!(
        "# \n\n",
        "## \n\nFirst part opening alpha prose.\n\n",
        "## \n\nFirst part opening beta prose.\n\n",
        "# \n\n",
        "## \n\nSecond part opening gamma prose.\n\n",
        "## \n\nSecond part opening delta prose.\n",
    );
    let init_parts = part_sess
        .import_with_registry(
            &reg,
            Some("parts.md"),
            untitled_parts_md.as_bytes().to_vec(),
        )
        .expect("import untitled parts manuscript");
    assert_eq!(init_parts.tree.len(), 2);
    let part1_id = init_parts.tree[0].id;
    let part2_id = init_parts.tree[1].id;
    assert_eq!(init_parts.tree[0].title, "");
    assert_eq!(init_parts.tree[1].title, "");
    part_sess
        .set_typography(
            1,
            TypographyPatch {
                added_pages: Some(vec![
                    quire_core::model::AddedPage {
                        id: "after-part-1".into(),
                        kind: quire_core::model::AddedPageKind::Epigraph,
                        position: quire_core::model::AddedPagePosition::AfterDivider {
                            node_id: part1_id,
                        },
                        starts_on: quire_core::model::AddedPageStart::Recto,
                        name: "Part 1 Epigraph".into(),
                        heading: None,
                        text: Some("Opening motto.".into()),
                        source: None,
                        asset_id: None,
                        framing: quire_core::model::PageArtworkFraming::default(),
                        list_in_contents: false,
                        enabled: true,
                    },
                    quire_core::model::AddedPage {
                        id: "after-part-2".into(),
                        kind: quire_core::model::AddedPageKind::Epigraph,
                        position: quire_core::model::AddedPagePosition::AfterDivider {
                            node_id: part2_id,
                        },
                        starts_on: quire_core::model::AddedPageStart::Recto,
                        name: "Part 2 Epigraph".into(),
                        heading: None,
                        text: Some("Second motto.".into()),
                        source: None,
                        asset_id: None,
                        framing: quire_core::model::PageArtworkFraming::default(),
                        list_in_contents: false,
                        enabled: true,
                    },
                ]),
                ..Default::default()
            },
        )
        .expect("attach AfterDivider pages to untitled parts");

    let identical_stage = part_sess
        .stage_replace_manuscript(
            &reg,
            Some("parts.md"),
            untitled_parts_md.as_bytes().to_vec(),
            quire_core::session::ReplaceManuscriptStageOptions::default(),
        )
        .expect("stage identical untitled parts re-import");
    assert!(
        identical_stage.lost_containers.is_empty(),
        "identical re-import must not lose untitled parts: {:?}",
        identical_stage.lost_containers
    );
    assert_eq!(identical_stage.matched_chapters, 4);

    let expanded_parts_md =
        format!("{untitled_parts_md}\n## Added Epilogue\n\nNew closing prose.\n");
    let expanded_stage = part_sess
        .stage_replace_manuscript(
            &reg,
            Some("parts.md"),
            expanded_parts_md.into_bytes(),
            quire_core::session::ReplaceManuscriptStageOptions::default(),
        )
        .expect("stage count-changing untitled parts re-import");
    assert!(
        expanded_stage.lost_containers.is_empty(),
        "count-changing re-import must preserve untitled parts via matched descendant leaves: {:?}",
        expanded_stage.lost_containers
    );
    assert_eq!(expanded_stage.matched_chapters, 4);
    part_sess
        .apply_replace_manuscript(quire_core::session::ApplyReplaceManuscriptArgs {
            stage_id: expanded_stage.stage_id,
            expected_state_version: expanded_stage.state_version,
            source_digest: expanded_stage.source_digest,
        })
        .expect("apply expanded untitled parts replace");
    let preserved_pages = &part_sess.project().unwrap().volumes[0].layout.added_pages;
    assert_eq!(preserved_pages.len(), 2);
    assert_eq!(
        preserved_pages[0].position,
        quire_core::model::AddedPagePosition::AfterDivider { node_id: part1_id }
    );
    assert_eq!(
        preserved_pages[1].position,
        quire_core::model::AddedPagePosition::AfterDivider { node_id: part2_id }
    );
}

#[test]
fn structure_decision_split_rule_reporting_and_forward_compatible_deserialization() {
    use quire_core::importer::Importer;

    let txt_work = quire_core::importer::PlainTextImporter
        .import_with_policy(
            b"# One\n\nAlpha.\n\n# Two\n\nBeta.\n",
            quire_core::importer::StructurePolicy::H1PartsH2Chapters,
        )
        .expect("import plain text");
    assert_eq!(
        txt_work.structure_decision.as_ref().unwrap().split_rule,
        quire_core::diagnostics::ImportSplitRule::PlainTextHashHeadings
    );
    let md_h1_only_two_tier = quire_core::importer::MarkdownImporter
        .import_with_policy(
            b"# Alpha\n\nBody one.\n\n# Beta\n\nBody two.\n",
            quire_core::importer::StructurePolicy::H1PartsH2Chapters,
        )
        .expect("import H1-only markdown under H1PartsH2Chapters");
    let dec = md_h1_only_two_tier.structure_decision.as_ref().unwrap();
    assert_eq!(dec.part_count, 0);
    assert_eq!(dec.part_level, None);
    assert_eq!(dec.chapter_level, Some(1));
    assert_eq!(
        dec.split_rule,
        quire_core::diagnostics::ImportSplitRule::MarkdownH1Chapters
    );

    // Forward-compatible lenient deserialization of `Work.structure_decision`: unknown enum
    // variants deserialize to `None` instead of breaking archive loading.
    let raw_future_work = serde_json::json!({
        "metadata": { "title": "Future Archive", "authors": [] },
        "tree": [],
        "assets": { "items": {} },
        "structure_decision": {
            "policy": "future_policy_v9",
            "split_rule": "future_rule_v9",
            "heading_counts": [1, 2, 0, 0, 0, 0],
            "part_count": 0,
            "chapter_count": 2,
            "untitled_chapters": 0,
            "untitled_parts": 0,
            "dropped_empty_subheadings": 0,
            "preamble": "future_preamble"
        }
    });
    let loaded: Work =
        serde_json::from_value(raw_future_work).expect("lenient Work deserialization must succeed");
    assert!(loaded.structure_decision.is_none());
}

mod replace_source_properties {
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    use quire_core::archive::export_project_archive;
    use quire_core::importer::{ImportContext, ImportError, Importer, ImporterRegistry};
    use quire_core::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart, AssetId, AssetStore, Block,
        ChapterOverride, ImageSpec, Inline, LiteraryNode, NodeId, NodeKind, PageArtworkFraming,
        Project, Work, WorkMetadata,
    };
    use quire_core::session::{
        ApplyReplaceManuscriptArgs, ChromeAssetPolicy, QuireSession, ReplaceManuscriptStageOptions,
        ReplaceMatchDecision, ReplaceMatchEvidence, ReplaceMatchReviewKind, SplitsMigrationStatus,
    };
    use quire_core::testkit::{SeededRng, run_seeded};

    #[derive(serde::Serialize, serde::Deserialize)]
    struct WorkPayload {
        work: Work,
        assets: Vec<(String, String, Vec<u8>)>,
    }

    struct PayloadImporter;

    impl Importer for PayloadImporter {
        fn format_id(&self) -> &'static str {
            "md"
        }

        fn extensions(&self) -> &'static [&'static str] {
            &["md"]
        }

        fn can_import(&self, filename: &str, _head: &[u8]) -> bool {
            filename.ends_with(".md")
        }

        fn import_with_context(
            &self,
            bytes: &[u8],
            _ctx: &mut ImportContext<'_>,
        ) -> Result<Work, ImportError> {
            let mut p: WorkPayload = serde_json::from_slice(bytes)
                .map_err(|e| ImportError::InvalidArchive(e.to_string()))?;
            p.work.assets = AssetStore::default();
            for (id, mime, data) in p.assets {
                p.work.assets.insert(id, mime, data);
            }
            Ok(p.work)
        }
    }

    fn payload_registry() -> ImporterRegistry {
        let mut reg = ImporterRegistry::new();
        reg.register(PayloadImporter);
        reg
    }

    fn encode_work(work: &Work) -> Vec<u8> {
        let assets = work
            .assets
            .items
            .iter()
            .map(|(id, a)| (id.0.clone(), a.mime.clone(), a.bytes.to_vec()))
            .collect();
        serde_json::to_vec(&WorkPayload {
            work: work.clone(),
            assets,
        })
        .unwrap()
    }

    fn svg_bytes(seed_tag: u64) -> Vec<u8> {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='64' height='64'><rect width='64' height='64' fill='#{:06x}'/><text>{seed_tag}</text></svg>",
            (seed_tag as u32) & 0x00FF_FFFF
        )
        .into_bytes()
    }

    fn make_after_divider_page(id: &str, cid: NodeId, name: &str) -> AddedPage {
        AddedPage {
            id: id.into(),
            kind: AddedPageKind::Epigraph,
            position: AddedPagePosition::AfterDivider { node_id: cid },
            starts_on: AddedPageStart::Recto,
            name: name.into(),
            heading: None,
            text: Some(format!("Motto for {name}.")),
            source: None,
            asset_id: None,
            framing: PageArtworkFraming::default(),
            list_in_contents: false,
            enabled: true,
        }
    }

    fn session_from_project(project: &Project) -> QuireSession {
        let bytes = export_project_archive(project).expect("export seeded project archive");
        let mut sess = QuireSession::new();
        sess.load_project_archive(&bytes)
            .expect("load seeded project archive");
        sess
    }

    fn apply_stage(
        sess: &mut QuireSession,
        stage: &quire_core::session::ReplaceManuscriptStageReport,
    ) -> quire_core::session::StructureReport {
        sess.apply_replace_manuscript(ApplyReplaceManuscriptArgs {
            stage_id: stage.stage_id.clone(),
            expected_state_version: stage.state_version,
            source_digest: stage.source_digest.clone(),
        })
        .expect("apply staged replace")
    }

    fn gen_seeded_work(rng: &mut SeededRng, tag_base: u64) -> Work {
        let mut next_id = 1u32;
        let mut alloc = || {
            let id = NodeId(next_id);
            next_id += 1;
            id
        };
        let mut assets = AssetStore::default();
        let asset_count = 2 + rng.range(4);
        let asset_ids: Vec<AssetId> = (0..asset_count)
            .map(|i| {
                let id = format!("media/fig-{i}.svg");
                assets.insert(id.clone(), "image/svg+xml", svg_bytes(tag_base + i as u64));
                AssetId(id)
            })
            .collect();

        let make_leaf = |rng: &mut SeededRng, id: NodeId, idx: usize| -> LiteraryNode {
            let title_kind = rng.range(4);
            let title = match title_kind {
                0 => String::new(),
                1 => "Interlude".to_string(),
                _ => format!("Chapter {idx} {}", rng.next_u64() % 1000),
            };
            let mut blocks = Vec::new();
            if title.is_empty() && rng.bool_pct(25) {
                // Image-only untitled leaf.
                let aid = rng.choose(&asset_ids).clone();
                blocks.push(Block::Image {
                    asset_id: aid,
                    alt: "plate".into(),
                    caption: None,
                });
            } else {
                let para_count = 1 + rng.range(3);
                for p in 0..para_count {
                    blocks.push(Block::paragraph(vec![Inline::Text(format!(
                        "Leaf {idx} paragraph {p} token {}.",
                        rng.next_u64() % 100_000
                    ))]));
                    if rng.bool_pct(45) {
                        let aid = rng.choose(&asset_ids).clone();
                        let caption = rng
                            .bool_pct(50)
                            .then(|| format!("Caption {idx}-{p}-{}", rng.next_u64() % 10_000));
                        blocks.push(Block::Image {
                            asset_id: aid,
                            alt: format!("img-{p}"),
                            caption,
                        });
                    }
                }
            }
            LiteraryNode {
                id,
                kind: NodeKind::Chapter,
                title,
                blocks,
                children: Vec::new(),
            }
        };

        let mut tree = Vec::new();
        let mut leaf_seq = 0usize;
        let top_count = 2 + rng.range(3);
        for t in 0..top_count {
            if rng.bool_pct(65) {
                let outer_id = alloc();
                let outer_title = if rng.bool_pct(40) {
                    String::new()
                } else {
                    format!("Part {t}")
                };
                let mut children = Vec::new();
                let child_count = 1 + rng.range(3);
                for c in 0..child_count {
                    if rng.bool_pct(35) {
                        let inner_id = alloc();
                        let inner_title = if rng.bool_pct(60) {
                            String::new()
                        } else {
                            format!("Book {t}-{c}")
                        };
                        let mut grand = Vec::new();
                        let grand_count = 1 + rng.range(2);
                        for _ in 0..grand_count {
                            leaf_seq += 1;
                            grand.push(make_leaf(rng, alloc(), leaf_seq));
                        }
                        let inner_blocks = if rng.bool_pct(30) {
                            vec![Block::paragraph(vec![Inline::Text(format!(
                                "Inner container intro {tag_base:#x}-{t}-{c}."
                            ))])]
                        } else {
                            Vec::new()
                        };
                        children.push(LiteraryNode {
                            id: inner_id,
                            kind: NodeKind::Part,
                            title: inner_title,
                            blocks: inner_blocks,
                            children: grand,
                        });
                    } else {
                        leaf_seq += 1;
                        children.push(make_leaf(rng, alloc(), leaf_seq));
                    }
                }
                let outer_blocks = if rng.bool_pct(30) {
                    vec![Block::paragraph(vec![Inline::Text(format!(
                        "Outer container intro {tag_base:#x}-{t}."
                    ))])]
                } else {
                    Vec::new()
                };
                tree.push(LiteraryNode {
                    id: outer_id,
                    kind: if rng.bool_pct(50) {
                        NodeKind::Volume
                    } else {
                        NodeKind::Part
                    },
                    title: outer_title,
                    blocks: outer_blocks,
                    children,
                });
            } else {
                leaf_seq += 1;
                tree.push(make_leaf(rng, alloc(), leaf_seq));
            }
        }

        Work {
            metadata: WorkMetadata {
                title: "Seeded Codex".into(),
                ..Default::default()
            },
            tree,
            assets,
            next_node_id: Some(next_id),
            ..Default::default()
        }
    }

    fn attach_seeded_project_state(work: Work, rng: &mut SeededRng) -> Project {
        let mut project = Project::from_work(work.clone());
        project
            .custom_assets
            .insert("initials/D.svg", "image/svg+xml", svg_bytes(99_001));

        let leaves = work.reading_order_nodes();
        // Optional 2-volume split when >= 4 leaves exist.
        if leaves.len() >= 4 && rng.bool_pct(50) {
            let split_at = 2 + rng.range(leaves.len() - 3);
            let mut v1 = project.volumes[0].clone();
            let mut v2 = project.volumes[0].clone();
            v1.id = 1;
            v2.id = 2;
            v1.node_ids = leaves[..split_at].iter().map(|n| n.id).collect();
            v2.node_ids = leaves[split_at..].iter().map(|n| n.id).collect();
            project.volumes = vec![v1, v2];
        }

        // Attach chapter overrides to random leaves in their owning volume.
        for vol in &mut project.volumes {
            for &nid in &vol.node_ids {
                if rng.bool_pct(40) {
                    vol.layout.chapter_overrides.insert(
                        nid,
                        ChapterOverride {
                            leading_delta_pt: -0.3,
                            tracking_em: -0.01,
                            drop_cap_asset: rng
                                .bool_pct(60)
                                .then(|| AssetId("initials/D.svg".into())),
                            ..Default::default()
                        },
                    );
                }
            }
        }

        // Attach divider assets & AfterDivider pages to containers.
        fn collect_cids(nodes: &[LiteraryNode], out: &mut Vec<NodeId>) {
            for n in nodes {
                if !n.children.is_empty() {
                    out.push(n.id);
                    collect_cids(&n.children, out);
                }
            }
        }
        let mut cids = Vec::new();
        collect_cids(&work.tree, &mut cids);
        let book_asset_ids: Vec<AssetId> = work.assets.items.keys().cloned().collect();
        for (i, &cid) in cids.iter().enumerate() {
            if rng.bool_pct(50) && !book_asset_ids.is_empty() {
                project.volumes[0]
                    .layout
                    .divider_page_assets
                    .insert(cid, rng.choose(&book_asset_ids).clone());
            }
            if rng.bool_pct(50) {
                project.volumes[0]
                    .layout
                    .added_pages
                    .push(make_after_divider_page(
                        &format!("div-page-{i}"),
                        cid,
                        &format!("Divider Note {i}"),
                    ));
            }
        }

        // Attach occurrence caption overrides to random image blocks.
        for leaf in &leaves {
            for (idx, block) in leaf.blocks.iter().enumerate() {
                if let Block::Image { asset_id, .. } = block
                    && rng.bool_pct(55)
                {
                    let spec = project.image_overrides.entry(asset_id.clone()).or_default();
                    spec.occurrence_caption_overrides.insert(
                        ImageSpec::occurrence_key_path(leaf.id, &[idx]),
                        format!("Custom caption {}:{}", leaf.id.0, idx),
                    );
                }
            }
        }

        project
            .validate()
            .expect("generated seeded project must be valid");
        project
    }

    fn remap_work_asset_ids(work: &Work, remap: &HashMap<AssetId, AssetId>) -> Work {
        fn rewrite_blocks(blocks: &mut [Block], remap: &HashMap<AssetId, AssetId>) {
            for b in blocks {
                match b {
                    Block::Image { asset_id, .. } => {
                        if let Some(next) = remap.get(asset_id) {
                            *asset_id = next.clone();
                        }
                    }
                    Block::BlockQuote(inner) => rewrite_blocks(inner, remap),
                    _ => {}
                }
            }
        }
        fn rewrite_nodes(nodes: &mut [LiteraryNode], remap: &HashMap<AssetId, AssetId>) {
            for n in nodes {
                rewrite_blocks(&mut n.blocks, remap);
                rewrite_nodes(&mut n.children, remap);
            }
        }
        let mut cloned = work.clone();
        rewrite_nodes(&mut cloned.tree, remap);
        let mut next_assets = AssetStore::default();
        for (old_id, asset) in work.assets.items.iter() {
            let next_id = remap.get(old_id).cloned().unwrap_or_else(|| old_id.clone());
            next_assets.insert(next_id.0, asset.mime.clone(), asset.bytes.clone());
        }
        cloned.assets = next_assets;
        cloned
    }

    #[test]
    fn replace_source_identity_property_matches_everything_with_zero_review_rows() {
        let reg = payload_registry();
        run_seeded("replace-identity", 64, |seed, rng| {
            let work = gen_seeded_work(rng, seed.wrapping_mul(31));
            let project = attach_seeded_project_state(work.clone(), rng);
            let before_ch_ov: usize = project
                .volumes
                .iter()
                .map(|v| v.layout.chapter_overrides.len())
                .sum();
            let before_img_ov = project.image_overrides.clone();
            let before_added: usize = project
                .volumes
                .iter()
                .map(|v| v.layout.added_pages.len())
                .sum();

            let mut sess = session_from_project(&project);
            let stage = sess
                .stage_replace_manuscript(
                    &reg,
                    Some("same.md"),
                    encode_work(&work),
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: true,
                        ..Default::default()
                    },
                )
                .expect("stage identity replace");

            assert_eq!(stage.before_chapters, stage.after_chapters);
            assert_eq!(stage.matched_chapters, stage.before_chapters);
            assert_eq!(stage.matched_by_position_fallback, 0);
            assert!(
                stage.review_rows.is_empty(),
                "seed={seed:#x}: {:?}",
                stage.review_rows
            );
            assert_eq!(stage.review_rows_omitted, 0);
            assert!(stage.added_chapters.is_empty());
            assert!(stage.removed_chapters.is_empty());
            assert!(stage.lost_containers.is_empty());
            assert_eq!(stage.splits_status, SplitsMigrationStatus::Preserved);
            assert_eq!(stage.chapter_overrides_migrated, before_ch_ov);
            assert_eq!(stage.chapter_overrides_dropped, 0);
            assert_eq!(stage.divider_overrides_dropped, 0);
            assert_eq!(stage.images_dropped_overrides, 0);
            assert_eq!(stage.added_pages_preserved, before_added);

            apply_stage(&mut sess, &stage);
            let after = sess.project().unwrap();
            after.validate().expect("valid after identity replace");
            assert_eq!(after.image_overrides, before_img_ov);
        });
    }

    #[test]
    fn replace_source_asset_id_permutation_invariance_property() {
        let reg = payload_registry();
        run_seeded("replace-asset-perm", 48, |seed, rng| {
            let work = gen_seeded_work(rng, seed.wrapping_mul(17));
            let project = attach_seeded_project_state(work.clone(), rng);

            // Build an edited incoming revision (prepend a paragraph to chapter 0 if prose exists).
            let mut edited = work.clone();
            if let Some(first_leaf) = edited.tree.first_mut()
                && first_leaf.children.is_empty()
            {
                first_leaf.blocks.insert(
                    0,
                    Block::paragraph(vec![Inline::Text("Inserted preface paragraph.".into())]),
                );
            }

            // Permute every asset ID in the incoming copy while preserving exact image bytes.
            let old_keys: Vec<AssetId> = edited.assets.items.keys().cloned().collect();
            let mut perm_indices: Vec<usize> = (0..old_keys.len()).collect();
            rng.shuffle(&mut perm_indices);
            let remap: HashMap<AssetId, AssetId> = old_keys
                .iter()
                .enumerate()
                .map(|(i, old_id)| {
                    (
                        old_id.clone(),
                        AssetId(format!("OEBPS/permuted-{}-{}.svg", perm_indices[i], i)),
                    )
                })
                .collect();
            let permuted = remap_work_asset_ids(&edited, &remap);

            let mut sess_a = session_from_project(&project);
            let stage_a = sess_a
                .stage_replace_manuscript(
                    &reg,
                    Some("a.md"),
                    encode_work(&edited),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage original ids");

            let mut sess_b = session_from_project(&project);
            let stage_b = sess_b
                .stage_replace_manuscript(
                    &reg,
                    Some("b.md"),
                    encode_work(&permuted),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage permuted ids");

            assert_eq!(stage_a.matched_chapters, stage_b.matched_chapters);
            assert_eq!(
                stage_a.images_preserved_overrides,
                stage_b.images_preserved_overrides
            );
            assert_eq!(
                stage_a.images_dropped_overrides,
                stage_b.images_dropped_overrides
            );
            assert_eq!(stage_a.chrome_assets, stage_b.chrome_assets);
            assert_eq!(stage_a.review_rows, stage_b.review_rows);

            apply_stage(&mut sess_a, &stage_a);
            apply_stage(&mut sess_b, &stage_b);
            let pa = sess_a.project().unwrap();
            let pb = sess_b.project().unwrap();
            assert_eq!(pa.image_overrides, pb.image_overrides);
            let keys_a: BTreeSet<&AssetId> = pa.work().unwrap().assets.items.keys().collect();
            let keys_b: BTreeSet<&AssetId> = pb.work().unwrap().assets.items.keys().collect();
            assert_eq!(keys_a, keys_b);
        });
    }

    #[test]
    fn replace_source_uncaptioned_shift_never_silently_transfers_caption_override_property() {
        let reg = payload_registry();
        run_seeded("replace-uncaptioned-shift", 64, |seed, rng| {
            let aid = AssetId("media/shared-plate.svg".into());
            let para_count = 5 + rng.range(4);
            let paras: Vec<String> = (0..para_count)
                .map(|p| format!("Distinct paragraph {p} seed {seed:#x}."))
                .collect();

            // Place 1..=2 uncaptioned images at distinct paragraph gaps, then delete the first
            // (overridden) image and insert a new uncaptioned image at a different gap so the
            // uncaptioned count stays strictly equal.
            let old_slot = rng.range(para_count - 1);
            let mut new_slot = rng.range(para_count - 1);
            if new_slot == old_slot {
                new_slot = (old_slot + 1) % (para_count - 1);
            }
            // Ensure adjacent prose blocks around `new_slot` do not share either `prev` or `next`
            // paragraph with `old_slot` (true disjoint prose context).
            if new_slot.abs_diff(old_slot) <= 1 {
                new_slot = if old_slot >= 2 { 0 } else { para_count - 2 };
            }
            assert!(new_slot.abs_diff(old_slot) > 1);

            let build_work = |img_slot: usize| -> Work {
                let mut blocks = Vec::new();
                for (i, text) in paras.iter().enumerate() {
                    blocks.push(Block::paragraph(vec![Inline::Text(text.clone())]));
                    if i == img_slot {
                        blocks.push(Block::Image {
                            asset_id: aid.clone(),
                            alt: "plate".into(),
                            caption: None,
                        });
                    }
                }
                let mut assets = AssetStore::default();
                assets.insert(aid.0.clone(), "image/svg+xml", svg_bytes(seed ^ 0xA5A5));
                Work {
                    metadata: WorkMetadata {
                        title: "Shift Codex".into(),
                        ..Default::default()
                    },
                    tree: vec![LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Chapter One".into(),
                        blocks,
                        children: Vec::new(),
                    }],
                    assets,
                    next_node_id: Some(2),
                    ..Default::default()
                }
            };

            let old_work = build_work(old_slot);
            let new_work = build_work(new_slot);
            let old_img_idx = old_slot + 1;
            let new_img_idx = new_slot + 1;
            let old_occ_key = ImageSpec::occurrence_key_path(NodeId(1), &[old_img_idx]);
            let new_occ_key = ImageSpec::occurrence_key_path(NodeId(1), &[new_img_idx]);

            let mut project = Project::from_work(old_work);
            let mut spec = ImageSpec::default();
            spec.occurrence_caption_overrides
                .insert(old_occ_key, "Pinned Custom Caption".into());
            project.image_overrides.insert(aid.clone(), spec);

            let mut sess = session_from_project(&project);
            let new_bytes = encode_work(&new_work);

            // Default options: MUST NOT silently transfer override; emits review row defaulting Drop.
            let stage_drop = sess
                .stage_replace_manuscript(
                    &reg,
                    Some("shifted.md"),
                    new_bytes.clone(),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage shifted default");
            assert_eq!(stage_drop.images_preserved_overrides, 0);
            assert_eq!(stage_drop.images_dropped_overrides, 1);
            assert_eq!(stage_drop.review_rows.len(), 1);
            assert_eq!(
                stage_drop.review_rows[0].kind,
                ReplaceMatchReviewKind::FigureCaptionOverride
            );
            assert_eq!(
                stage_drop.review_rows[0].decision,
                ReplaceMatchDecision::Drop
            );
            let row_id = stage_drop.review_rows[0].row_id.clone();

            // Applying default drops the override cleanly without leaking onto the new figure.
            apply_stage(&mut sess, &stage_drop);
            assert!(!sess.project().unwrap().image_overrides.contains_key(&aid));

            // Undo, then re-stage with explicit `Keep` -> transfers accurately onto `new_occ_key`.
            sess.undo().expect("undo default apply");
            let stage_keep = sess
                .stage_replace_manuscript(
                    &reg,
                    Some("shifted.md"),
                    new_bytes,
                    ReplaceManuscriptStageOptions {
                        match_overrides: BTreeMap::from([(
                            row_id.clone(),
                            ReplaceMatchDecision::Keep,
                        )]),
                        ..Default::default()
                    },
                )
                .expect("stage shifted keep");
            assert_eq!(stage_keep.images_preserved_overrides, 1);
            assert_eq!(stage_keep.images_dropped_overrides, 0);
            assert_eq!(stage_keep.review_rows.len(), 1);
            assert_eq!(stage_keep.review_rows[0].row_id, row_id);
            assert_eq!(
                stage_keep.review_rows[0].decision,
                ReplaceMatchDecision::Keep
            );

            apply_stage(&mut sess, &stage_keep);
            let after = sess.project().unwrap();
            after.validate().expect("valid after explicit keep");
            assert_eq!(
                after.image_overrides[&aid]
                    .occurrence_caption_overrides
                    .get(&new_occ_key)
                    .map(String::as_str),
                Some("Pinned Custom Caption")
            );
        });
    }

    #[test]
    fn replace_source_nested_reordered_untitled_containers_match_innermost_first_property() {
        let reg = payload_registry();
        run_seeded("replace-nested-untitled-containers", 64, |seed, rng| {
            let mut next_id = 1u32;
            let mut alloc = || {
                let id = NodeId(next_id);
                next_id += 1;
                id
            };

            // Build 2..=3 outer untitled containers, each containing 1..=3 inner untitled Parts
            // (including same-kind Part-inside-Part nesting!), each with 1..=2 unique chapters.
            // Track exact `(container_id -> set of original leaf titles)` to verify zero swaps!
            let mut expected_cont_leaves: HashMap<NodeId, BTreeSet<String>> = HashMap::new();
            let mut tree = Vec::new();
            let outer_count = 2 + rng.range(2);
            let mut leaf_counter = 0usize;
            for o in 0..outer_count {
                let outer_id = alloc();
                let outer_kind = if rng.bool_pct(50) {
                    NodeKind::Part
                } else {
                    NodeKind::Volume
                };
                let mut outer_set = BTreeSet::new();
                let inner_count = 1 + rng.range(3);
                let mut inner_nodes = Vec::new();
                for _ in 0..inner_count {
                    let inner_id = alloc();
                    let mut inner_set = BTreeSet::new();
                    let ch_count = 1 + rng.range(2);
                    let mut chapters = Vec::new();
                    for _ in 0..ch_count {
                        leaf_counter += 1;
                        let title = if rng.bool_pct(40) {
                            String::new()
                        } else {
                            format!("Section {o}-{leaf_counter}")
                        };
                        let prose = format!("Unique prose {seed:#x}-{leaf_counter}.");
                        let key = if title.is_empty() {
                            prose.clone()
                        } else {
                            title.clone()
                        };
                        inner_set.insert(key.clone());
                        outer_set.insert(key);
                        chapters.push(LiteraryNode {
                            id: alloc(),
                            kind: NodeKind::Chapter,
                            title,
                            blocks: vec![Block::paragraph(vec![Inline::Text(prose)])],
                            children: Vec::new(),
                        });
                    }
                    expected_cont_leaves.insert(inner_id, inner_set);
                    inner_nodes.push(LiteraryNode {
                        id: inner_id,
                        kind: NodeKind::Part,
                        title: String::new(),
                        blocks: Vec::new(),
                        children: chapters,
                    });
                }
                expected_cont_leaves.insert(outer_id, outer_set);
                tree.push(LiteraryNode {
                    id: outer_id,
                    kind: outer_kind,
                    title: String::new(),
                    blocks: Vec::new(),
                    children: inner_nodes,
                });
            }

            let old_work = Work {
                metadata: WorkMetadata {
                    title: "Nested Untitled".into(),
                    ..Default::default()
                },
                tree: tree.clone(),
                next_node_id: Some(next_id),
                ..Default::default()
            };
            let mut project = Project::from_work(old_work);
            let mut sorted_cids: Vec<NodeId> = expected_cont_leaves.keys().copied().collect();
            sorted_cids.sort_by_key(|id| id.0);
            for (i, cid) in sorted_cids.into_iter().enumerate() {
                project.volumes[0]
                    .layout
                    .added_pages
                    .push(make_after_divider_page(
                        &format!("p-{i}"),
                        cid,
                        &format!("Div {cid:?}"),
                    ));
            }

            // Reorder outer containers and inner containers randomly, and renumber raw incoming IDs.
            let mut reordered_tree = tree;
            rng.shuffle(&mut reordered_tree);
            for outer in &mut reordered_tree {
                rng.shuffle(&mut outer.children);
            }
            let mut raw_id = 100u32;
            fn renumber(nodes: &mut [LiteraryNode], raw: &mut u32) {
                for n in nodes {
                    n.id = NodeId(*raw);
                    *raw += 1;
                    renumber(&mut n.children, raw);
                }
            }
            renumber(&mut reordered_tree, &mut raw_id);

            let incoming_work = Work {
                metadata: WorkMetadata {
                    title: "Nested Untitled".into(),
                    ..Default::default()
                },
                tree: reordered_tree,
                next_node_id: Some(raw_id),
                ..Default::default()
            };

            let mut sess = session_from_project(&project);
            let stage = sess
                .stage_replace_manuscript(
                    &reg,
                    Some("reordered.md"),
                    encode_work(&incoming_work),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage reordered nested untitled");

            assert!(
                stage.lost_containers.is_empty(),
                "seed={seed:#x}: lost containers {:?}",
                stage.lost_containers
            );
            assert_eq!(stage.added_pages_preserved, expected_cont_leaves.len());
            assert!(stage.added_pages_dropped.is_empty());

            apply_stage(&mut sess, &stage);
            let after_project = sess.project().unwrap();
            after_project
                .validate()
                .expect("valid after nested untitled replace");

            // Verify every container NodeId kept its exact original descendant leaf set (no inner/outer swap).
            fn collect_actual(nodes: &[LiteraryNode], out: &mut HashMap<NodeId, BTreeSet<String>>) {
                for n in nodes {
                    if !n.children.is_empty() {
                        let mut set = BTreeSet::new();
                        fn gather_leaves(ns: &[LiteraryNode], set: &mut BTreeSet<String>) {
                            for x in ns {
                                if x.children.is_empty() {
                                    set.insert(if x.title.is_empty() {
                                        x.blocks[0].plain_text()
                                    } else {
                                        x.title.clone()
                                    });
                                } else {
                                    gather_leaves(&x.children, set);
                                }
                            }
                        }
                        gather_leaves(&n.children, &mut set);
                        out.insert(n.id, set);
                        collect_actual(&n.children, out);
                    }
                }
            }
            let mut actual = HashMap::new();
            collect_actual(&after_project.work().unwrap().tree, &mut actual);
            assert_eq!(
                actual, expected_cont_leaves,
                "seed={seed:#x}: innermost-first container matching swapped or lost container IDs"
            );
        });
    }

    #[test]
    fn replace_source_staged_report_matches_applied_result_and_undo_redo_round_trips_property() {
        let reg = payload_registry();
        run_seeded("replace-report-apply-undo-redo", 48, |seed, rng| {
            let old_work = gen_seeded_work(rng, seed.wrapping_mul(13));
            let project = attach_seeded_project_state(old_work.clone(), rng);
            let before_volumes = project.volumes.clone();
            let before_tree = serde_json::to_value(&project.work().unwrap().tree).unwrap();
            let before_image_overrides = project.image_overrides.clone();
            let before_work_assets: BTreeMap<AssetId, Vec<u8>> = project
                .work()
                .unwrap()
                .assets
                .items
                .iter()
                .map(|(k, v)| (k.clone(), v.bytes.to_vec()))
                .collect();
            let before_custom_assets: BTreeMap<AssetId, Vec<u8>> = project
                .custom_assets
                .items
                .iter()
                .map(|(k, v)| (k.clone(), v.bytes.to_vec()))
                .collect();

            // Mutate a copy of old_work to trigger a realistic mix of exact matches, renames,
            // prose edits, added/removed chapters, and asset changes.
            let mut incoming = old_work.clone();
            fn mutate_leaves(nodes: &mut [LiteraryNode], rng: &mut SeededRng, seed: u64) {
                for n in nodes {
                    if n.children.is_empty() {
                        if rng.bool_pct(35) {
                            n.title = format!("Renamed {}", rng.next_u64() % 100_000);
                            if let Some(first) = n.blocks.first_mut()
                                && matches!(first, Block::Paragraph { .. })
                            {
                                *first = Block::paragraph(vec![Inline::Text(format!(
                                    "Rewritten opening prose {seed:#x} {}.",
                                    rng.next_u64() % 100_000
                                ))]);
                            }
                        }
                    } else {
                        mutate_leaves(&mut n.children, rng, seed);
                    }
                }
            }
            mutate_leaves(&mut incoming.tree, rng, seed);
            if rng.bool_pct(40) {
                let fresh = NodeId(incoming.next_node_id.unwrap_or(100));
                incoming.next_node_id = Some(fresh.0 + 1);
                incoming.tree.push(LiteraryNode {
                    id: fresh,
                    kind: NodeKind::Chapter,
                    title: format!("Appended Epilogue {}", seed % 997),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Brand new closing prose.".into(),
                    )])],
                    children: Vec::new(),
                });
            }

            let base_opts = ReplaceManuscriptStageOptions {
                preserve_nudges: rng.bool_pct(50),
                chrome_asset_policy: if rng.bool_pct(50) {
                    ChromeAssetPolicy::PromoteToCustom
                } else {
                    ChromeAssetPolicy::ClearUnmatched
                },
                ..Default::default()
            };
            let incoming_bytes = encode_work(&incoming);

            let mut sess = session_from_project(&project);

            let initial_stage = sess
                .stage_replace_manuscript(
                    &reg,
                    Some("mutated.md"),
                    incoming_bytes.clone(),
                    base_opts.clone(),
                )
                .expect("initial stage");

            // Build a second option set flipping a random subset of review rows to Keep.
            let mut mixed_opts = base_opts.clone();
            for row in &initial_stage.review_rows {
                if rng.bool_pct(50) {
                    mixed_opts
                        .match_overrides
                        .insert(row.row_id.clone(), ReplaceMatchDecision::Keep);
                }
            }

            for opts in [base_opts, mixed_opts] {
                let stage = sess
                    .stage_replace_manuscript(
                        &reg,
                        Some("mutated.md"),
                        incoming_bytes.clone(),
                        opts,
                    )
                    .expect("stage plan");
                let applied_struct = apply_stage(&mut sess, &stage);
                let after = sess.project().unwrap();
                after.validate().expect("project valid after apply");

                // Staged report == Applied result exact parity assertions.
                assert_eq!(
                    after.work().unwrap().reading_order_nodes().len(),
                    stage.after_chapters
                );
                assert_eq!(
                    applied_struct.chapter_count,
                    after.work().unwrap().chapter_nodes().len()
                );
                let actual_ch_ov: usize = after
                    .volumes
                    .iter()
                    .map(|v| v.layout.chapter_overrides.len())
                    .sum();
                assert_eq!(actual_ch_ov, stage.chapter_overrides_migrated);
                let actual_div_ov: usize = after
                    .volumes
                    .iter()
                    .map(|v| {
                        v.layout
                            .divider_page_assets
                            .keys()
                            .chain(v.layout.divider_page_framings.keys())
                            .collect::<BTreeSet<_>>()
                            .len()
                    })
                    .sum();
                assert_eq!(actual_div_ov, stage.divider_overrides_migrated);
                let actual_added: usize = after
                    .volumes
                    .iter()
                    .map(|v| v.layout.added_pages.len())
                    .sum();
                assert_eq!(actual_added, stage.added_pages_preserved);
                assert_eq!(
                    after.image_overrides.len(),
                    stage.images_preserved_overrides
                );
                assert!(
                    after
                        .volumes
                        .iter()
                        .all(|v| v.layout.keep_with_next_blocks.is_empty())
                );
                match stage.splits_status {
                    SplitsMigrationStatus::ResetToSingleVolume => {
                        assert_eq!(after.volumes.len(), 1)
                    }
                    SplitsMigrationStatus::Preserved => {
                        assert_eq!(after.volumes.len(), before_volumes.len())
                    }
                }

                let after_tree = serde_json::to_value(&after.work().unwrap().tree).unwrap();
                let after_volumes = after.volumes.clone();
                let after_img_ov = after.image_overrides.clone();

                // Undo restores pre-apply state bit-for-bit.
                sess.undo().expect("undo replace source");
                let undone = sess.project().unwrap();
                undone.validate().expect("project valid after undo");
                assert_eq!(
                    serde_json::to_value(&undone.work().unwrap().tree).unwrap(),
                    before_tree
                );
                assert_eq!(undone.volumes, before_volumes);
                assert_eq!(undone.image_overrides, before_image_overrides);
                let undone_work_assets: BTreeMap<AssetId, Vec<u8>> = undone
                    .work()
                    .unwrap()
                    .assets
                    .items
                    .iter()
                    .map(|(k, v)| (k.clone(), v.bytes.to_vec()))
                    .collect();
                let undone_custom_assets: BTreeMap<AssetId, Vec<u8>> = undone
                    .custom_assets
                    .items
                    .iter()
                    .map(|(k, v)| (k.clone(), v.bytes.to_vec()))
                    .collect();
                assert_eq!(undone_work_assets, before_work_assets);
                assert_eq!(undone_custom_assets, before_custom_assets);

                // Redo restores post-apply state bit-for-bit, then undo back for the next pass.
                sess.redo().expect("redo replace source");
                let redone = sess.project().unwrap();
                redone.validate().expect("project valid after redo");
                assert_eq!(
                    serde_json::to_value(&redone.work().unwrap().tree).unwrap(),
                    after_tree
                );
                assert_eq!(redone.volumes, after_volumes);
                assert_eq!(redone.image_overrides, after_img_ov);
                sess.undo().expect("undo redo before next pass");
            }
        });
    }

    #[test]
    fn replace_source_renumbering_ambiguity_and_volume_boundary_invariants_property() {
        let reg = payload_registry();
        run_seeded("replace-renumber-ambiguity-boundary", 32, |seed, rng| {
            // 1. Renumbered chapters and containers after inserting a new leading Part & Chapter:
            //    content and descendant-leaf evidence must override generic "Chapter N" / "Part N"
            //    titles so overrides, exclusions, and AfterDivider pages never shift by one.
            let part_count = 2 + rng.range(2);
            let mut next_id = 1u32;
            let mut alloc = || {
                let id = NodeId(next_id);
                next_id += 1;
                id
            };
            let mut old_tree = Vec::new();
            let mut old_part_ids = Vec::new();
            let mut old_leaf_ids = Vec::new();
            let mut leaf_no = 0usize;
            for p in 0..part_count {
                let pid = alloc();
                old_part_ids.push(pid);
                let mut chs = Vec::new();
                for _ in 0..2 {
                    leaf_no += 1;
                    let lid = alloc();
                    old_leaf_ids.push(lid);
                    chs.push(LiteraryNode {
                        id: lid,
                        kind: NodeKind::Chapter,
                        title: format!("Chapter {leaf_no}"),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Distinct prose seed {seed:#x} part {p} leaf {leaf_no}."
                        ))])],
                        children: Vec::new(),
                    });
                }
                old_tree.push(LiteraryNode {
                    id: pid,
                    kind: NodeKind::Part,
                    title: format!("Part {}", p + 1),
                    blocks: Vec::new(),
                    children: chs,
                });
            }
            let old_work = Work {
                metadata: WorkMetadata {
                    title: "Renumbered Book".into(),
                    ..Default::default()
                },
                tree: old_tree.clone(),
                next_node_id: Some(next_id),
                ..Default::default()
            };
            let mut project = Project::from_work(old_work);
            // Attach a distinct drop cap / nudge on the first leaf and an AfterDivider on Part 1.
            let tracked_leaf = old_leaf_ids[0];
            let tracked_part = old_part_ids[0];
            project.volumes[0].layout.chapter_overrides.insert(
                tracked_leaf,
                ChapterOverride {
                    leading_delta_pt: -0.3,
                    ..Default::default()
                },
            );
            project.volumes[0]
                .layout
                .added_pages
                .push(make_after_divider_page(
                    "div-p1",
                    tracked_part,
                    "Part One Epigraph",
                ));

            // Insert a brand-new Part 1 / Chapter 1 at the front and renumber all existing parts
            // and chapters by +1.
            let mut inc_tree = vec![LiteraryNode {
                id: NodeId(900),
                kind: NodeKind::Part,
                title: "Part 1".into(),
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(901),
                    kind: NodeKind::Chapter,
                    title: "Chapter 1".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                        "Brand new inserted opening {seed:#x}."
                    ))])],
                    children: Vec::new(),
                }],
            }];
            let mut new_ch = 1usize;
            for (p_idx, mut part) in old_tree.into_iter().enumerate() {
                part.id = NodeId(910 + p_idx as u32 * 10);
                part.title = format!("Part {}", p_idx + 2);
                for (c_idx, ch) in part.children.iter_mut().enumerate() {
                    new_ch += 1;
                    ch.id = NodeId(911 + p_idx as u32 * 10 + c_idx as u32);
                    ch.title = format!("Chapter {new_ch}");
                }
                inc_tree.push(part);
            }
            let inc_work = Work {
                metadata: WorkMetadata {
                    title: "Renumbered Book".into(),
                    ..Default::default()
                },
                tree: inc_tree,
                next_node_id: Some(999),
                ..Default::default()
            };

            let mut sess = session_from_project(&project);
            let mut opts = ReplaceManuscriptStageOptions {
                preserve_nudges: true,
                ..Default::default()
            };
            opts.match_overrides
                .insert("chapter:999->0:deadbeef".into(), ReplaceMatchDecision::Keep);
            let stage = sess
                .stage_replace_manuscript(&reg, Some("renum.md"), encode_work(&inc_work), opts)
                .expect("stage renumbered replace");
            assert_eq!(stage.matched_chapters, old_leaf_ids.len());
            assert!(stage.lost_containers.is_empty());
            assert!(stage.review_rows.is_empty());
            assert!(
                stage.options.match_overrides.is_empty(),
                "unapplied stale match_overrides keys must be pruned from report.options"
            );
            apply_stage(&mut sess, &stage);
            let after = sess.project().unwrap();
            after.validate().expect("valid after renumbered replace");
            let after_work = after.work().unwrap();
            assert_eq!(
                after_work.find_node(tracked_leaf).unwrap().title,
                "Chapter 2",
                "seed={seed:#x}: tracked leaf must follow its prose to renumbered Chapter 2"
            );
            assert_eq!(
                after_work.find_node(tracked_part).unwrap().title,
                "Part 2",
                "seed={seed:#x}: tracked part must follow its leaves to renumbered Part 2"
            );
            assert!(
                after.volumes[0]
                    .layout
                    .chapter_overrides
                    .contains_key(&tracked_leaf)
            );
            assert_eq!(after.volumes[0].layout.added_pages.len(), 1);

            // 2. Duplicate-titled chapters whose prose changed must NOT silently zip: they emit
            //    AmbiguousCandidate review rows defaulting to Drop and transfer only on Keep.
            let dup_old = Work {
                metadata: WorkMetadata {
                    title: "Dup Titles".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Interlude".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Old interlude A {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Interlude".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Old interlude B {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(3),
                ..Default::default()
            };
            let mut dup_proj = Project::from_work(dup_old);
            dup_proj.volumes[0].layout.chapter_overrides.insert(
                NodeId(1),
                ChapterOverride {
                    leading_delta_pt: -0.25,
                    ..Default::default()
                },
            );
            let dup_new = Work {
                metadata: WorkMetadata {
                    title: "Dup Titles".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(10),
                        kind: NodeKind::Chapter,
                        title: "Interlude".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Rewritten interlude X {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(11),
                        kind: NodeKind::Chapter,
                        title: "Interlude".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Rewritten interlude Y {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(12),
                ..Default::default()
            };
            let mut dup_sess = session_from_project(&dup_proj);
            let dup_bytes = encode_work(&dup_new);
            let dup_drop = dup_sess
                .stage_replace_manuscript(
                    &reg,
                    Some("dup.md"),
                    dup_bytes.clone(),
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: true,
                        ..Default::default()
                    },
                )
                .expect("stage duplicate title drop");
            assert_eq!(dup_drop.chapter_overrides_migrated, 0);
            assert_eq!(dup_drop.review_rows.len(), 1);
            assert_eq!(
                dup_drop.review_rows[0].evidence,
                ReplaceMatchEvidence::AmbiguousCandidate
            );
            assert_eq!(dup_drop.review_rows[0].decision, ReplaceMatchDecision::Drop);
            let dup_row_id = dup_drop.review_rows[0].row_id.clone();

            let dup_keep = dup_sess
                .stage_replace_manuscript(
                    &reg,
                    Some("dup.md"),
                    dup_bytes,
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: true,
                        match_overrides: BTreeMap::from([(
                            dup_row_id.clone(),
                            ReplaceMatchDecision::Keep,
                        )]),
                        ..Default::default()
                    },
                )
                .expect("stage duplicate title keep");
            assert_eq!(dup_keep.chapter_overrides_migrated, 1);
            assert_eq!(dup_keep.review_rows[0].decision, ReplaceMatchDecision::Keep);
            assert_eq!(
                dup_keep.options.match_overrides.get(&dup_row_id),
                Some(&ReplaceMatchDecision::Keep)
            );

            // 3. Renumbering + opening-sentence typo fix on a multi-paragraph chapter still matches
            //    automatically via closing-240-char fingerprint (zero shift, zero review rows),
            //    whereas a short chapter whose entire text changed under heading renumbering refuses
            //    silent title hijack onto the newly inserted Chapter 1 and emits AmbiguousCandidate.
            let long_closing = format!(
                "Closing passage seed {seed:#x} that stays unchanged across opening typo edits in the chapter body so tail corroboration binds the renumbered heading cleanly even after a brand new chapter is inserted ahead of it."
            );
            let opening_edit_old = Work {
                metadata: WorkMetadata {
                    title: "Opening Typo Renum".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1".into(),
                        blocks: vec![
                            Block::paragraph(vec![Inline::Text(format!(
                                "Initial opening sentence with a tpyo seed {seed:#x} padded out past two hundred forty characters so opening and closing windows are distinct: {}",
                                "alpha ".repeat(40)
                            ))]),
                            Block::paragraph(vec![Inline::Text(long_closing.clone())]),
                        ],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Chapter 2".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Second chapter prose seed {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(3),
                ..Default::default()
            };
            let mut opening_proj = Project::from_work(opening_edit_old);
            opening_proj.volumes[0].layout.chapter_overrides.insert(
                NodeId(1),
                ChapterOverride {
                    leading_delta_pt: -0.2,
                    ..Default::default()
                },
            );
            let opening_edit_new = Work {
                metadata: WorkMetadata {
                    title: "Opening Typo Renum".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(10),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Brand new inserted chapter one {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(11),
                        kind: NodeKind::Chapter,
                        title: "Chapter 2".into(),
                        blocks: vec![
                            Block::paragraph(vec![Inline::Text(format!(
                                "Initial opening sentence with a typo fixed seed {seed:#x} padded out past two hundred forty characters so opening and closing windows are distinct: {}",
                                "alpha ".repeat(40)
                            ))]),
                            Block::paragraph(vec![Inline::Text(long_closing)]),
                        ],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(12),
                        kind: NodeKind::Chapter,
                        title: "Chapter 3".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Second chapter prose seed {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(13),
                ..Default::default()
            };
            let mut opening_sess = session_from_project(&opening_proj);
            let opening_stage = opening_sess
                .stage_replace_manuscript(
                    &reg,
                    Some("opening-fix.md"),
                    encode_work(&opening_edit_new),
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: true,
                        ..Default::default()
                    },
                )
                .expect("stage renumbered opening typo fix");
            assert_eq!(opening_stage.matched_chapters, 2);
            assert_eq!(opening_stage.chapter_overrides_migrated, 1);
            assert!(opening_stage.review_rows.is_empty());
            apply_stage(&mut opening_sess, &opening_stage);
            assert_eq!(
                opening_sess
                    .project()
                    .unwrap()
                    .work()
                    .unwrap()
                    .find_node(NodeId(1))
                    .unwrap()
                    .title,
                "Chapter 2",
                "seed={seed:#x}: opening-edited chapter must follow closing prose to Chapter 2"
            );

            // Short chapter fully rewritten under heading renumbering must NOT silently hijack
            // brand-new Chapter 1; it emits an AmbiguousCandidate review row defaulting to Drop.
            let short_old = Work {
                metadata: WorkMetadata {
                    title: "Short Renum".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Old short first chapter {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Chapter 2".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Stable second chapter {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(3),
                ..Default::default()
            };
            let mut short_proj = Project::from_work(short_old);
            short_proj.volumes[0].layout.chapter_overrides.insert(
                NodeId(1),
                ChapterOverride {
                    leading_delta_pt: -0.3,
                    ..Default::default()
                },
            );
            let short_new = Work {
                metadata: WorkMetadata {
                    title: "Short Renum".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(10),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Brand new prelude {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(11),
                        kind: NodeKind::Chapter,
                        title: "Chapter 2".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Totally rewritten old first chapter {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(12),
                        kind: NodeKind::Chapter,
                        title: "Chapter 3".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(format!(
                            "Stable second chapter {seed:#x}."
                        ))])],
                        children: Vec::new(),
                    },
                ],
                next_node_id: Some(13),
                ..Default::default()
            };
            let mut short_sess = session_from_project(&short_proj);
            let short_stage = short_sess
                .stage_replace_manuscript(
                    &reg,
                    Some("short-renum.md"),
                    encode_work(&short_new),
                    ReplaceManuscriptStageOptions {
                        preserve_nudges: true,
                        ..Default::default()
                    },
                )
                .expect("stage short renumbered rewrite");
            assert_eq!(short_stage.matched_chapters, 1);
            assert_eq!(short_stage.chapter_overrides_migrated, 0);
            assert_eq!(short_stage.review_rows.len(), 1);
            assert_eq!(
                short_stage.review_rows[0].evidence,
                ReplaceMatchEvidence::AmbiguousCandidate
            );
            assert_eq!(
                short_stage.review_rows[0].decision,
                ReplaceMatchDecision::Drop
            );

            // 4. Shared 240+ char boilerplate footer across every chapter must NOT become
            //    "unique" once sibling chapters match: deleting excluded Beta and adding Delta
            //    must keep Beta apart from Delta. Beta stays, still excluded, because a file
            //    without a chapter left out of print says nothing about removing it, and Delta
            //    is added and included.
            let shared_footer = format!(
                "Shared serial notice seed {seed:#x} repeated verbatim at the end of every chapter in the manuscript so the closing two hundred forty characters are identical across all chapters and must never be treated as a unique closing fingerprint for unmatched chapters."
            );
            let make_boiler_ch = |id: u32, title: &str, open: &str| LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: title.into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text(format!(
                        "{open} seed {seed:#x} {}",
                        "body ".repeat(50)
                    ))]),
                    Block::paragraph(vec![Inline::Text(shared_footer.clone())]),
                ],
                children: Vec::new(),
            };
            let boiler_old = Work {
                metadata: WorkMetadata {
                    title: "Shared Footer".into(),
                    ..Default::default()
                },
                tree: vec![
                    make_boiler_ch(1, "Alpha", "Opening Alpha"),
                    make_boiler_ch(2, "Beta", "Opening Beta"),
                    make_boiler_ch(3, "Gamma", "Opening Gamma"),
                ],
                next_node_id: Some(4),
                ..Default::default()
            };
            let mut boiler_proj = Project::from_work(boiler_old);
            boiler_proj.volumes[0].node_ids = vec![NodeId(1), NodeId(3)]; // Beta excluded
            let boiler_new = Work {
                metadata: WorkMetadata {
                    title: "Shared Footer".into(),
                    ..Default::default()
                },
                tree: vec![
                    make_boiler_ch(10, "Alpha", "Opening Alpha"),
                    make_boiler_ch(11, "Gamma", "Opening Gamma"),
                    make_boiler_ch(12, "Delta", "Opening Delta"),
                ],
                next_node_id: Some(13),
                ..Default::default()
            };
            let mut boiler_sess = session_from_project(&boiler_proj);
            let boiler_stage = boiler_sess
                .stage_replace_manuscript(
                    &reg,
                    Some("boiler.md"),
                    encode_work(&boiler_new),
                    ReplaceManuscriptStageOptions::default(),
                )
                .expect("stage shared footer replace");
            assert_eq!(boiler_stage.matched_chapters, 2);
            assert_eq!(boiler_stage.added_chapters, vec!["Delta".to_string()]);
            assert!(boiler_stage.removed_chapters.is_empty());
            assert!(boiler_stage.lost_user_renames_or_exclusions.is_empty());
            assert!(boiler_stage.review_rows.is_empty());
            apply_stage(&mut boiler_sess, &boiler_stage);
            let boiler_after = boiler_sess.project().unwrap();
            let titles: Vec<&str> = boiler_after
                .work()
                .unwrap()
                .reading_order_nodes()
                .iter()
                .map(|n| n.title.as_str())
                .collect();
            assert_eq!(
                titles,
                ["Alpha", "Beta", "Gamma", "Delta"],
                "seed={seed:#x}"
            );
            assert_eq!(
                boiler_after.volumes[0].node_ids.len(),
                3,
                "seed={seed:#x}: newly added Delta must remain included, never inherit Beta's exclusion"
            );
            assert!(
                !boiler_after.included_leaf_ids().contains(&NodeId(2)),
                "seed={seed:#x}: Beta stays left out"
            );
        });
    }

    /// What the old target chapter carries into Replace Source.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum CarriedState {
        Nothing,
        Excluded,
        DropCap,
        Nudges,
        /// Nudges with `preserve_nudges: false`: reset either way, so nothing to carry.
        NudgesReset,
    }

    /// How the incoming manuscript changes the target chapter.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum ProseChange {
        Unchanged,
        FirstParagraphRewritten,
        LastParagraphRewritten,
        /// One word changed in the first and last paragraphs: no fingerprint corroborates, but
        /// most of the prose is the same.
        LightEdit,
        /// Same title, all prose new: only the title links old and new.
        Rewritten,
        /// New title and new prose: only the position links old and new.
        RetitledRewritten,
    }

    #[test]
    fn replace_source_carries_chapter_state_silently_only_with_prose_evidence_property() {
        const TITLES: [&str; 4] = ["The Harbor", "The Bridge", "The Ford", "The Tower"];
        const TARGET: usize = 2;
        const FOOTER: &str = "This chapter belongs to the serial edition published weekly by \
            the harbor press, reprinted with corrections, and distributed to subscribers along \
            the coast with the compliments of the editors and the printers who set it by hand.";
        fn paragraph(title: &str, p: usize, edited: bool) -> String {
            format!(
                "{title} paragraph {p} follows the keeper {p} along the {} shore while the tide {} \
                 the stones near the old customs house.",
                if edited { "eastern" } else { "western" },
                [
                    "turns", "climbs", "covers", "leaves", "floods", "drains", "breaks", "rests"
                ][p]
            )
        }
        fn rewritten(p: usize) -> String {
            format!(
                "Rewritten story {p}: a lantern maker counts gulls at dusk, sells copper wicks, \
                 and argues with the miller about the price of oil in winter number {p}."
            )
        }
        fn chapter(id: u32, title: &str, paragraphs: Vec<String>, footer: bool) -> LiteraryNode {
            let mut blocks: Vec<Block> = paragraphs
                .into_iter()
                .map(|t| Block::paragraph(vec![Inline::Text(t)]))
                .collect();
            if footer {
                blocks.push(Block::paragraph(vec![Inline::Text(FOOTER.into())]));
            }
            LiteraryNode {
                id: NodeId(id),
                kind: NodeKind::Chapter,
                title: title.into(),
                blocks,
                children: Vec::new(),
            }
        }
        fn book(footer: bool, change: Option<ProseChange>) -> Work {
            let tree = TITLES
                .iter()
                .enumerate()
                .map(|(i, title)| {
                    let change = if i == TARGET { change } else { None };
                    let mut title = (*title).to_string();
                    let paragraphs = (0..8)
                        .map(|p| match change {
                            Some(ProseChange::Rewritten | ProseChange::RetitledRewritten) => {
                                rewritten(p)
                            }
                            Some(ProseChange::FirstParagraphRewritten) if p == 0 => rewritten(p),
                            Some(ProseChange::LastParagraphRewritten) if p == 7 => rewritten(p),
                            Some(ProseChange::LightEdit) => paragraph(&title, p, p == 0 || p == 7),
                            _ => paragraph(&title, p, false),
                        })
                        .collect();
                    if change == Some(ProseChange::RetitledRewritten) {
                        title = "The Lantern Maker".into();
                    }
                    chapter(i as u32 + 1, &title, paragraphs, footer)
                })
                .collect();
            Work {
                metadata: WorkMetadata {
                    title: "Coast Serial".into(),
                    ..Default::default()
                },
                tree,
                next_node_id: Some(TITLES.len() as u32 + 1),
                ..Default::default()
            }
        }

        let reg = payload_registry();
        let target_old = NodeId(TARGET as u32 + 1);
        let drop_cap = AssetId("initials/D.svg".into());
        let changes = [
            ProseChange::Unchanged,
            ProseChange::FirstParagraphRewritten,
            ProseChange::LastParagraphRewritten,
            ProseChange::LightEdit,
            ProseChange::Rewritten,
            ProseChange::RetitledRewritten,
        ];
        let states = [
            CarriedState::Nothing,
            CarriedState::Excluded,
            CarriedState::DropCap,
            CarriedState::Nudges,
            CarriedState::NudgesReset,
        ];
        for footer in [false, true] {
            for change in changes {
                for state in states {
                    let case = format!("footer={footer} change={change:?} state={state:?}");
                    let mut project = Project::from_work(book(footer, None));
                    project
                        .custom_assets
                        .insert("initials/D.svg", "image/svg+xml", svg_bytes(7));
                    let vol = &mut project.volumes[0];
                    match state {
                        CarriedState::Nothing => {}
                        CarriedState::Excluded => vol.node_ids.retain(|id| *id != target_old),
                        CarriedState::DropCap => {
                            vol.layout.chapter_overrides.insert(
                                target_old,
                                ChapterOverride {
                                    leading_delta_pt: 0.0,
                                    tracking_em: 0.0,
                                    drop_cap_asset: Some(drop_cap.clone()),
                                    ..Default::default()
                                },
                            );
                        }
                        CarriedState::Nudges | CarriedState::NudgesReset => {
                            vol.layout.chapter_overrides.insert(
                                target_old,
                                ChapterOverride {
                                    leading_delta_pt: 0.5,
                                    tracking_em: 0.02,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                    project.validate().expect("valid project");
                    let opts = ReplaceManuscriptStageOptions {
                        preserve_nudges: state == CarriedState::Nudges,
                        ..Default::default()
                    };
                    let stateful =
                        !matches!(state, CarriedState::Nothing | CarriedState::NudgesReset);
                    let evidence_backed = matches!(
                        change,
                        ProseChange::Unchanged
                            | ProseChange::FirstParagraphRewritten
                            | ProseChange::LastParagraphRewritten
                            | ProseChange::LightEdit
                    );
                    let expected_row = (stateful && !evidence_backed).then_some(
                        if change == ProseChange::Rewritten {
                            ReplaceMatchEvidence::TitleOnly
                        } else {
                            ReplaceMatchEvidence::PositionalOnly
                        },
                    );

                    let mut sess = session_from_project(&project);
                    let before = sess.project().unwrap().clone();
                    let incoming = encode_work(&book(footer, Some(change)));
                    let staged = sess
                        .stage_replace_manuscript(
                            &reg,
                            Some("coast.md"),
                            incoming.clone(),
                            opts.clone(),
                        )
                        .unwrap_or_else(|e| panic!("{case}: stage: {e}"));
                    let rows: Vec<_> = staged
                        .review_rows
                        .iter()
                        .filter(|r| r.kind == ReplaceMatchReviewKind::ChapterOverride)
                        .collect();
                    match expected_row {
                        None => assert!(rows.is_empty(), "{case}: unexpected rows {rows:?}"),
                        Some(evidence) => {
                            assert_eq!(rows.len(), 1, "{case}: {rows:?}");
                            assert_eq!(rows[0].evidence, evidence, "{case}");
                            assert_eq!(rows[0].decision, ReplaceMatchDecision::Drop, "{case}");
                            assert!(rows[0].old_context.is_some(), "{case}");
                            assert!(rows[0].candidate_new_context.is_some(), "{case}");
                        }
                    }
                    let row_id = rows.first().map(|r| r.row_id.clone());

                    let mut decisions = vec![ReplaceMatchDecision::Drop];
                    if row_id.is_some() {
                        decisions.push(ReplaceMatchDecision::Keep);
                    }
                    for decision in decisions {
                        let mut opts = opts.clone();
                        if let Some(id) = &row_id {
                            opts.match_overrides.insert(id.clone(), decision);
                        }
                        let stage = sess
                            .stage_replace_manuscript(
                                &reg,
                                Some("coast.md"),
                                incoming.clone(),
                                opts,
                            )
                            .unwrap_or_else(|e| panic!("{case}: restage: {e}"));
                        // Carried means: the old node identity survives onto the new prose.
                        let carried = evidence_backed
                            || !stateful && change == ProseChange::Rewritten
                            || decision == ReplaceMatchDecision::Keep;
                        apply_stage(&mut sess, &stage);
                        let after = sess.project().unwrap();
                        let work = after.work().unwrap();
                        let leaves = work.reading_order_nodes();
                        let target_new = leaves[TARGET].id;
                        let case = format!("{case} decision={decision:?}");

                        // The staged report equals the applied result.
                        assert_eq!(
                            stage.matched_chapters,
                            if carried { 4 } else { 3 },
                            "{case}"
                        );
                        assert_eq!(leaves.len(), stage.after_chapters, "{case}");
                        let overrides: usize = after
                            .volumes
                            .iter()
                            .map(|v| v.layout.chapter_overrides.len())
                            .sum();
                        assert_eq!(overrides, stage.chapter_overrides_migrated, "{case}");
                        assert_eq!(target_new == target_old, carried, "{case}");
                        let included = after.included_leaf_ids().contains(&target_new);
                        let override_on_target =
                            after.volumes[0].layout.chapter_overrides.get(&target_new);
                        match state {
                            CarriedState::Excluded => {
                                assert_eq!(included, !carried, "{case}");
                                assert_eq!(
                                    stage.lost_user_renames_or_exclusions.is_empty(),
                                    carried,
                                    "{case}"
                                );
                            }
                            CarriedState::DropCap => {
                                assert!(included, "{case}");
                                assert_eq!(
                                    override_on_target.and_then(|o| o.drop_cap_asset.as_ref()),
                                    carried.then_some(&drop_cap),
                                    "{case}"
                                );
                            }
                            CarriedState::Nudges => {
                                assert_eq!(override_on_target.is_some(), carried, "{case}");
                            }
                            CarriedState::Nothing | CarriedState::NudgesReset => {
                                assert!(included, "{case}");
                                assert!(override_on_target.is_none(), "{case}");
                            }
                        }

                        // One Undo restores everything.
                        sess.undo().unwrap_or_else(|e| panic!("{case}: undo: {e}"));
                        let undone = sess.project().unwrap();
                        assert_eq!(
                            serde_json::to_value(&undone.work().unwrap().tree).unwrap(),
                            serde_json::to_value(&before.work().unwrap().tree).unwrap(),
                            "{case}"
                        );
                        assert_eq!(undone.volumes, before.volumes, "{case}");
                        assert_eq!(undone.image_overrides, before.image_overrides, "{case}");
                    }
                }
            }
        }
    }
}

#[test]
fn history_stamps_protect_both_stacks_across_intervening_edits_and_book_changes() {
    let mut session = common::make_session(make_flat_work(2, 10), false).unwrap();
    let archive = session.export_project_archive().unwrap();
    let stamp = |s: &QuireSession| s.inspect_structure(0, 0).unwrap().state_version;
    let first = stamp(&session);
    session
        .edit_block(NodeId(1), 0, "New opening".into())
        .unwrap();
    let edited = stamp(&session);
    session.execute(CoreCommand::UndoAt(edited)).unwrap();
    let undone = stamp(&session);
    session.load_project_archive(&archive).unwrap();
    session
        .edit_block(NodeId(2), 0, "New ending".into())
        .unwrap();
    session
        .edit_block(NodeId(1), 0, "Second opening".into())
        .unwrap();
    session.undo().unwrap();
    let current = stamp(&session);
    for stale in [first, edited, undone] {
        for command in [CoreCommand::UndoAt(stale), CoreCommand::RedoAt(stale)] {
            assert!(matches!(
                session.execute(command),
                Err(SessionError::StalePreview { expected, actual }) if expected == stale && actual == current
            ));
            assert_eq!(
                (stamp(&session), session.undo_depth(), session.redo_depth()),
                (current, 1, 1)
            );
        }
    }
    session.execute(CoreCommand::RedoAt(current)).unwrap();
    assert_eq!((session.undo_depth(), session.redo_depth()), (2, 0));
}

/// Wire name of a JSON-reachable command; the exhaustive match makes a new variant fail here
/// until its wire form is listed below.
fn core_command_wire_name(cmd: &CoreCommand) -> &'static str {
    match cmd {
        CoreCommand::InspectStructure(_) => "inspect_structure",
        CoreCommand::GetVolumeSettings(_) => "get_volume_settings",
        CoreCommand::OrganizeLiterary(_) => "organize_literary",
        CoreCommand::FindChapterBreaks(_) => "find_chapter_breaks",
        CoreCommand::SetPhysicalSplits(_) => "set_physical_splits",
        CoreCommand::SetNodesExcluded(_) => "set_nodes_excluded",
        CoreCommand::ReadChapter(_) => "read_chapter",
        CoreCommand::SplitParagraph(_) => "split_paragraph",
        CoreCommand::JoinParagraph(_) => "join_paragraph",
        CoreCommand::MoveFigure(_) => "move_figure",
        CoreCommand::EditText(_) => "edit_text",
        CoreCommand::ReviewWords(_) => "review_words",
        CoreCommand::ListWordOccurrences(_) => "list_word_occurrences",
        CoreCommand::AcceptWords(_) => "accept_words",
        CoreCommand::RemoveAcceptedWords(_) => "remove_accepted_words",
        CoreCommand::ListAcceptedWords(_) => "list_accepted_words",
        CoreCommand::Undo => "undo",
        CoreCommand::Redo => "redo",
        CoreCommand::UndoAt(_) => "undo_at",
        CoreCommand::RedoAt(_) => "redo_at",
        CoreCommand::InspectImages(_) => "inspect_images",
        CoreCommand::ConfigureImage(_) => "configure_image",
        CoreCommand::SetImageDpiCaps(_) => "set_image_dpi_caps",
        CoreCommand::ApplyBookAssetBatch(_) => "apply_book_asset_batch",
        CoreCommand::DiscardBookAssetBatch(_) => "discard_book_asset_batch",
        CoreCommand::ExportPreset(_) => "export_preset",
        CoreCommand::InspectPreset(_) => "inspect_preset",
        CoreCommand::ApplyPreset(_) => "apply_preset",
        CoreCommand::ApplyReplaceManuscript(_) => "apply_replace_manuscript",
        CoreCommand::DiscardReplaceManuscript(_) => "discard_replace_manuscript",
        CoreCommand::SetTypography(_) => "set_typography",
        CoreCommand::SetImposition(_) => "set_imposition",
        CoreCommand::ResetSettings(_) => "reset_settings",
        CoreCommand::PreviewImposition(_) => "preview_imposition",
        CoreCommand::NudgeTrailingPages(_) => "nudge_trailing_pages",
        CoreCommand::PreviewChapter(_) => "preview_chapter",
        CoreCommand::CompileBook(_) => "compile_book",
        CoreCommand::ImposePdf(_) => "impose_pdf",
        CoreCommand::SetSessionLimits(_) => "set_session_limits",
        CoreCommand::GetTraces(_) => "get_traces",
        CoreCommand::CloseProject => "close_project",
        CoreCommand::ReplaceBookAsset(_)
        | CoreCommand::StageBookAssetBatch(_)
        | CoreCommand::ExportBookAssetsZip
        | CoreCommand::ExportManuscript(_)
        | CoreCommand::ExportTestPrint(_)
        | CoreCommand::GenerateCalibrationSheet(_) => {
            unreachable!("byte-carrying commands have no JSON wire form")
        }
    }
}

#[test]
fn every_json_core_command_parses_from_its_wire_form_and_byte_commands_do_not() {
    let spec = serde_json::to_string(&quire_core::impose::ImpositionSpec::default()).unwrap();
    let preview_imposition = format!(r#"{{"preview_imposition":{{"spec":{spec},"query":{{}}}}}}"#);
    let wire = [
        r#"{"inspect_structure":{"tree_offset":0,"tree_limit":50}}"#,
        r#"{"get_volume_settings":{"volume_id":1}}"#,
        r#"{"organize_literary":{"group":{"kind":"part","title":"I","member_ids":[1,2]}}}"#,
        r#"{"organize_literary":{"ungroup":{"node_id":3}}}"#,
        r#"{"organize_literary":{"update":{"node_id":3,"title":"T","kind":"chapter","excluded":true}}}"#,
        r#"{"organize_literary":{"merge_with_previous":{"node_id":3}}}"#,
        r#"{"organize_literary":{"split_at":{"points":[{"node_id":3,"block_index":2}]}}}"#,
        r#"{"organize_literary":{"split_at":{"points":[{"node_id":3,"block_index":2,"keep_block":true},{"node_id":3,"block_index":5}],"expected_state_version":7}}}"#,
        r#"{"find_chapter_breaks":{"rule":"chapter_label"}}"#,
        r#"{"find_chapter_breaks":{"scope_node_ids":[1],"rule":{"regex":{"pattern":"^Part","case_sensitive":true}},"max_chars":80,"include_headings":false}}"#,
        r#"{"find_chapter_breaks":{"rule":{"format":{"signal":"scene_breaks"}}}}"#,
        r#"{"find_chapter_breaks":{"rule":{"headings":{"levels":[1,2]}}}}"#,
        r#"{"set_physical_splits":{"explicit":{"splits":[{"title":"A","node_ids":[1]}],"subtitle_pattern":"Book {n}","dry_run":true,"expected_state_version":4}}}"#,
        r#"{"set_physical_splits":{"auto":{"node_ids":[1],"target_pages":300,"title_prefix":"P","respect_containers":false,"dry_run":false}}}"#,
        r#"{"set_nodes_excluded":{"node_ids":[1,2],"excluded":true}}"#,
        r#"{"split_paragraph":{"node_id":1,"block_index":0,"char_offset":3}}"#,
        r#"{"join_paragraph":{"node_id":1,"block_index":1}}"#,
        r#"{"move_figure":{"node_id":1,"block_index":1,"direction":"up"}}"#,
        r#"{"read_chapter":{"node_id":1,"offset":0,"limit":40,"format":"markup","include_inlines":true}}"#,
        r#"{"edit_text":{"edit_block":{"node_id":1,"block_index":0,"new_text":"x","format":"plain","align":"center"}}}"#,
        r#"{"edit_text":{"delete_blocks":{"node_id":1,"block_indices":[0,2]}}}"#,
        r#"{"edit_text":{"edit_block":{"node_id":1,"block_index":0,"align":"right","expected_state_version":3}}}"#,
        r#"{"edit_text":{"delete_blocks":{"node_id":1,"block_indices":[1],"expected_state_version":4}}}"#,
        r#"{"edit_text":{"replace":{"scope_node_ids":[1],"find":"a","replace":"b","options":{"case_sensitive":true,"include_titles":false,"whole_word":true},"dry_run":true,"expected_state_version":2}}}"#,
        r#"{"edit_text":{"replace":{"find":"(a)","replace":"$1","options":{"case_sensitive":true,"include_titles":false,"regex":true},"dry_run":true}}}"#,
        r#"{"edit_text":{"smart_typography":{"options":{"rules":["dashes"]},"dry_run":true}}}"#,
        r#"{"review_words":{"include_artifacts":true,"include_source_markers":true,"include_unknown_words":true,"offset":0,"limit":50}}"#,
        r#"{"list_word_occurrences":{"key":"etext","reason":"source_marker","offset":0,"limit":25}}"#,
        r#"{"accept_words":{"words":["Cthulhu"],"expected_state_version":1}}"#,
        r#"{"remove_accepted_words":{"words":["Cthulhu"],"expected_state_version":2}}"#,
        r#"{"list_accepted_words":{}}"#,
        r#"{"list_accepted_words":{"filter":"cthulhu"}}"#,
        r#""undo""#,
        r#""redo""#,
        r#"{"undo_at":4}"#,
        r#"{"redo_at":5}"#,
        r#"{"inspect_images":{"volume_id":1}}"#,
        r#"{"configure_image":{"asset_id":"img","spec":{}}}"#,
        r#"{"set_image_dpi_caps":{"enabled":false}}"#,
        r#"{"apply_book_asset_batch":{"batch_id":"b","selected_asset_ids":["img"],"expected_state_version":1}}"#,
        r#"{"discard_book_asset_batch":{"batch_id":"b"}}"#,
        r#"{"export_preset":{"volume_id":1}}"#,
        r#"{"inspect_preset":{"preset_json":"{}"}}"#,
        r#"{"apply_preset":{"preset_json":"{}","apply_direction":true}}"#,
        r#"{"apply_replace_manuscript":{"stage_id":"s","expected_state_version":1,"source_digest":"d"}}"#,
        r#"{"discard_replace_manuscript":{"stage_id":"s"}}"#,
        r#"{"set_typography":{"volume_id":1,"patch":{},"dry_run":true,"expected_state_version":3}}"#,
        r#"{"set_imposition":{"volume_id":1,"patch":{}}}"#,
        r#"{"reset_settings":{"volume_id":1,"typography":["toc"],"imposition":["format"],"expected_state_version":2}}"#,
        &preview_imposition,
        r#"{"nudge_trailing_pages":{"volume_id":1,"max_leading_delta_pt":0.5,"max_tracking_em":0.01,"dry_run":true}}"#,
        r#"{"preview_chapter":{"volume_id":1,"node_id":2,"max_pages":4,"page_offset":0,"allow_unassigned":false,"format":"svg","page_kind":"added_page","added_page_id":"x"}}"#,
        r#"{"compile_book":{"volume_id":1}}"#,
        r#"{"impose_pdf":{"volume_id":1,"signature_index":2,"all_signatures_zip":false}}"#,
        r#"{"set_session_limits":{"memory_profile":"low_memory","max_compile_pages":null}}"#,
        r#"{"get_traces":{"clear":true}}"#,
        r#""close_project""#,
    ];
    let mut seen = std::collections::BTreeSet::new();
    for raw in wire {
        let cmd: CoreCommand =
            serde_json::from_str(raw).unwrap_or_else(|e| panic!("{raw} must parse: {e}"));
        let name = core_command_wire_name(&cmd);
        assert!(
            raw.starts_with(&format!(r#"{{"{name}":"#)) || raw == format!(r#""{name}""#),
            "{raw} parsed as '{name}'"
        );
        assert!(!cmd.returns_bytes(), "{raw} answers in JSON");
        seen.insert(name);
    }
    let zip: CoreCommand =
        serde_json::from_str(r#"{"impose_pdf":{"volume_id":1,"all_signatures_zip":true}}"#)
            .unwrap();
    assert!(
        zip.returns_bytes(),
        "a JSON adapter must refuse the signatures zip"
    );
    assert_eq!(
        seen.len(),
        41,
        "every JSON command variant has a wire sample"
    );

    for raw in [
        r#"{"replace_book_asset":{}}"#,
        r#"{"stage_book_asset_batch":{}}"#,
        r#""export_book_assets_zip""#,
        r#"{"export_manuscript":{}}"#,
        r#"{"export_test_print":{"volume_id":1}}"#,
        r#"{"generate_calibration_sheet":{}}"#,
        r#"{"inspect_structure":{"tree_offset":"0"}}"#,
        r#"{"toggle_node_excluded":{"node_id":1}}"#,
        r#"{"undo_at":null}"#,
        r#"{"redo_at":-1}"#,
        r#"{"set_imposition":{"volume_id":1,"patch":{},"reset_page_paper":true}}"#,
        r#"{"edit_text":{"delete_block":{"node_id":1,"block_index":0}}}"#,
        r#"{"organize_literary":{"update":{"node_id":1,"extra":true}}}"#,
    ] {
        assert!(
            serde_json::from_str::<CoreCommand>(raw).is_err(),
            "{raw} must be rejected"
        );
    }
}

/// `set_session_limits` is a patch: an absent field keeps its value, `null` resets the page cap,
/// the reported limits always equal the session state, and a patch with any invalid field never
/// reaches the session, so no half of it applies.
#[test]
fn session_limits_patch_reports_the_resulting_state_and_applies_whole_or_not_at_all() {
    use quire_core::command::CoreOutput;
    use quire_core::testkit::run_seeded;
    use serde_json::{Value, json};

    const PROFILES: [&str; 3] = ["low_memory", "balanced", "fast"];

    run_seeded("session_limits_patch", 24, |seed, rng| {
        let mut session = QuireSession::new();
        let mut want_profile = session.memory_profile();
        let mut want_pages = session.max_compile_pages_override();
        for _ in 0..12 {
            let mut patch = serde_json::Map::new();
            if rng.bool_pct(50) {
                let name = *rng.choose(&PROFILES);
                patch.insert("memory_profile".into(), json!(name));
                want_profile = serde_json::from_value(json!(name)).unwrap();
            }
            if rng.bool_pct(50) {
                let pages = match rng.range(3) {
                    0 => None,
                    1 => Some(0),
                    _ => Some(1 + rng.range(5_000)),
                };
                patch.insert("max_compile_pages".into(), json!(pages));
                want_pages = pages;
            }
            let raw = json!({ "set_session_limits": Value::Object(patch.clone()) });
            let cmd: CoreCommand = serde_json::from_value(raw).unwrap();
            let Ok(CoreOutput::SessionLimitsSet(report)) = session.execute(cmd) else {
                panic!("seed={seed:#x}: set_session_limits must report limits for {patch:?}");
            };
            let (words, pages) = session.effective_compile_limits_info();
            assert_eq!(report.memory_profile, want_profile, "seed={seed:#x}");
            assert_eq!(report.memory_profile, session.memory_profile());
            assert_eq!(report.max_compile_pages, want_pages, "seed={seed:#x}");
            assert_eq!(
                report.max_compile_pages,
                session.max_compile_pages_override()
            );
            assert_eq!(
                report.effective_max_pages,
                (pages != usize::MAX).then_some(pages)
            );
            assert_eq!(
                report.effective_max_words,
                (words != usize::MAX).then_some(words)
            );
            assert_eq!(
                report.effective_max_pages.is_none(),
                want_pages == Some(0),
                "seed={seed:#x}: only a disabled cap reports no ceiling"
            );
        }

        let before = (
            session.memory_profile(),
            session.max_compile_pages_override(),
        );
        for raw in [
            json!({ "set_session_limits": { "memory_profile": "fast", "max_compile_pages": -1 } }),
            json!({ "set_session_limits": { "memory_profile": "huge", "max_compile_pages": 10 } }),
            json!({ "set_session_limits": { "memory_profile": "fast", "max_pages": 10 } }),
        ] {
            assert!(
                serde_json::from_value::<CoreCommand>(raw.clone()).is_err(),
                "seed={seed:#x}: {raw} must be rejected whole"
            );
        }
        assert_eq!(
            (
                session.memory_profile(),
                session.max_compile_pages_override()
            ),
            before
        );
    });
}

/// Seeded random walk over `CoreCommand` on an EPUB and a PDF project: a failed command leaves
/// `state_version`, history, and the project untouched; the project always validates; redo after
/// undo restores the exact project; and the `HistoryScope` the core reports for each history step
/// covers every literary node and block the step actually changed.
#[test]
fn seeded_command_walk_keeps_history_exact_and_reported_scopes_truthful() {
    use std::collections::BTreeMap;

    use quire_core::command::CoreOutput;
    use quire_core::impose::{ImpositionSpec, generate_calibration_sheet_pdf};
    use quire_core::model::AssetId;
    use quire_core::session::HistoryScope;
    use quire_core::testkit::{SeededRng, run_seeded};
    use serde_json::{Value, json};

    const STEPS: usize = 160;
    const MISSING: u32 = 9_999;

    fn strip_align(v: &mut Value) {
        match v {
            Value::Object(map) => {
                map.remove("align");
                map.values_mut().for_each(strip_align);
            }
            Value::Array(items) => items.iter_mut().for_each(strip_align),
            _ => {}
        }
    }

    /// Per-node text facts (kind, title, blocks without alignment); children are their own entries.
    #[derive(PartialEq)]
    struct NodeFacts {
        head: Value,
        blocks: Vec<Value>,
    }

    fn node_facts(session: &QuireSession) -> BTreeMap<NodeId, NodeFacts> {
        fn walk(nodes: &[LiteraryNode], out: &mut BTreeMap<NodeId, NodeFacts>) {
            for n in nodes {
                let blocks = n
                    .blocks
                    .iter()
                    .map(|b| {
                        let mut v = serde_json::to_value(b).unwrap();
                        strip_align(&mut v);
                        v
                    })
                    .collect();
                out.insert(
                    n.id,
                    NodeFacts {
                        head: json!([n.kind, n.title]),
                        blocks,
                    },
                );
                walk(&n.children, out);
            }
        }
        let mut out = BTreeMap::new();
        if let Some(work) = session.project().unwrap().work() {
            walk(&work.tree, &mut out);
        }
        out
    }

    fn canonical(session: &QuireSession) -> Value {
        let p = session.project().unwrap();
        json!({
            "work": p.work(),
            "volumes": p.volumes,
            "image_overrides": p.image_overrides,
        })
    }

    fn assert_scope_covers(
        scope: &HistoryScope,
        before: &BTreeMap<NodeId, NodeFacts>,
        after: &BTreeMap<NodeId, NodeFacts>,
        ctx: &str,
    ) {
        let ids: std::collections::BTreeSet<NodeId> =
            before.keys().chain(after.keys()).copied().collect();
        for id in ids {
            let (b, a) = (before.get(&id), after.get(&id));
            if b == a {
                continue;
            }
            assert!(
                scope.affects_text,
                "{ctx}: node {id:?} changed outside {scope:?}"
            );
            if let Some(nodes) = &scope.node_ids {
                assert!(
                    nodes.len() <= quire_core::policy::MAX_HISTORY_SCOPE_NODES,
                    "{ctx}: {scope:?}"
                );
                assert!(
                    nodes.contains(&id),
                    "{ctx}: node {id:?} changed outside {scope:?}"
                );
            }
            if let Some(blocks) = &scope.blocks {
                assert_eq!(
                    scope.node_ids.as_ref().map(Vec::len),
                    Some(1),
                    "{ctx}: {scope:?}"
                );
                let (Some(b), Some(a)) = (b, a) else {
                    panic!("{ctx}: in-place scope created or removed node {id:?}");
                };
                assert_eq!(
                    b.blocks.len(),
                    a.blocks.len(),
                    "{ctx}: in-place scope shifted blocks"
                );
                for (i, (x, y)) in b.blocks.iter().zip(&a.blocks).enumerate() {
                    assert!(
                        x == y || blocks.contains(&i),
                        "{ctx}: block {id:?}:{i} changed outside {scope:?}"
                    );
                }
            }
        }
    }

    fn cmd(v: Value) -> CoreCommand {
        serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("{v}: {e}"))
    }

    fn random_command(rng: &mut SeededRng, session: &QuireSession) -> CoreCommand {
        let work = session.project().unwrap().work();
        let leaves: Vec<(u32, usize)> = work
            .map(|w| {
                w.reading_order_nodes()
                    .into_iter()
                    .map(|n| (n.id.0, n.blocks.len()))
                    .collect()
            })
            .unwrap_or_default();
        let containers: Vec<u32> = work
            .map(|w| {
                w.tree
                    .iter()
                    .filter(|n| !n.children.is_empty())
                    .map(|n| n.id.0)
                    .collect()
            })
            .unwrap_or_default();
        let bad = rng.bool_pct(20);
        let invalid = leaves.is_empty() || bad;
        let (leaf, len) = if invalid {
            (MISSING, 1)
        } else {
            *rng.choose(&leaves)
        };
        let block = if invalid && rng.bool_pct(50) {
            10_000
        } else {
            rng.range(len.max(1))
        };
        let word = *rng.choose(&["quire", "leaf", "\"fold\"", "sewn -- thread"]);
        match rng.range(17) {
            0..=2 => cmd(json!({"edit_text": {"edit_block": {
                "node_id": leaf, "block_index": block, "new_text": format!("{word} {}", rng.range(9))}}})),
            3 => cmd(json!({"edit_text": {"edit_block": {
                "node_id": leaf, "block_index": block,
                "align": *rng.choose(&["center", "right", "inherit"])}}})),
            4 => cmd(json!({"edit_text": {"delete_blocks": {
                "node_id": leaf, "block_indices": [block]}}})),
            5 => cmd(json!({"edit_text": {"delete_blocks": {
                "node_id": leaf, "block_indices": [block, block + 1]}}})),
            6 => cmd(json!({"edit_text": {"replace": {
                "scope_node_ids": if rng.bool_pct(50) { json!(null) } else { json!([leaf]) },
                "find": *rng.choose(&["quire", "Lead", "Sub", "zzz"]), "replace": word,
                "options": {"case_sensitive": rng.bool_pct(50), "include_titles": rng.bool_pct(50)},
                "dry_run": false}}})),
            7 => cmd(json!({"edit_text": {"smart_typography": {
                "scope_node_ids": if rng.bool_pct(50) { json!(null) } else { json!([leaf]) },
                "options": {}, "dry_run": false}}})),
            8 => {
                let start = rng.range(leaves.len().max(1));
                let members: Vec<u32> = leaves.iter().skip(start).take(2).map(|l| l.0).collect();
                cmd(json!({"organize_literary": {"group": {
                    "kind": "part", "title": "Part", "member_ids": members}}}))
            }
            9 => {
                let id = containers.first().copied().unwrap_or(MISSING);
                cmd(json!({"organize_literary": {"ungroup": {"node_id": id}}}))
            }
            10 => {
                let excluded = if rng.bool_pct(50) {
                    json!(null)
                } else {
                    json!(rng.bool_pct(50))
                };
                cmd(json!({"organize_literary": {"update": {
                    "node_id": leaf, "title": format!("Renamed {}", rng.range(9)),
                    "excluded": excluded}}}))
            }
            11 => cmd(json!({"organize_literary": {"merge_with_previous": {"node_id": leaf}}})),
            12 => cmd(json!({"organize_literary": {"split_at": {
                "points": [{"node_id": leaf, "block_index": block, "keep_block": rng.bool_pct(20)}]}}})),
            13 => {
                let ids: Vec<u32> = leaves.iter().map(|l| l.0).collect();
                let cut = 1 + rng.range(ids.len().max(2) - 1);
                let splits = if invalid || ids.len() < 2 {
                    json!([{"title": "Only", "node_ids": [MISSING]}])
                } else {
                    json!([{"title": "I", "node_ids": ids[..cut]}, {"title": "II", "node_ids": ids[cut..]}])
                };
                cmd(
                    json!({"set_physical_splits": {"explicit": {"splits": splits, "dry_run": false}}}),
                )
            }
            14 => cmd(json!({"set_typography": {"patch": if bad {
                json!({"font_size_pt": 1000.0})
            } else {
                json!({"font_size_pt": 9.0 + rng.range(6) as f64, "justify": rng.bool_pct(50)})
            }}})),
            15 => cmd(json!({"set_imposition": {"patch": if bad {
                json!({"sheet_width_mm": -5.0})
            } else {
                json!({"sheets_per_signature": 1 + rng.range(8), "balance_signatures": rng.bool_pct(50)})
            }}})),
            _ => {
                if rng.bool_pct(50) {
                    cmd(json!({"organize_literary": {"update": {
                        "node_id": leaf, "excluded": rng.bool_pct(50)}}}))
                } else {
                    let id = if bad { "missing.png" } else { "img/fig.png" };
                    cmd(json!({"configure_image": {
                        "asset_id": id, "spec": {"grayscale": rng.bool_pct(50)}}}))
                }
            }
        }
    }

    fn epub_session(seed: u64) -> QuireSession {
        let mut assets = AssetStore::default();
        assets.insert("img/fig.png", "image/png", common::make_png(8, 8));
        let tree = (1..=5u32)
            .map(|i| {
                let mut blocks = vec![
                    Block::paragraph(vec![Inline::Text(format!("Lead quire {seed:x} {i}."))]),
                    Block::heading(2, vec![Inline::Text(format!("Sub {i}"))]),
                    Block::paragraph(vec![Inline::Text(format!("\"Tail\" -- leaf {i}."))]),
                ];
                if i == 2 {
                    blocks.push(Block::Image {
                        asset_id: AssetId("img/fig.png".into()),
                        alt: "fig".into(),
                        caption: None,
                    });
                }
                LiteraryNode {
                    id: NodeId(i),
                    kind: NodeKind::Chapter,
                    title: format!("Chapter {i}"),
                    blocks,
                    children: Vec::new(),
                }
            })
            .collect();
        let work = Work {
            metadata: WorkMetadata {
                title: "History Walk".into(),
                ..Default::default()
            },
            tree,
            assets,
            next_node_id: Some(6),
            ..Default::default()
        };
        common::make_session(work, false).unwrap()
    }

    let pdf_bytes = generate_calibration_sheet_pdf(&ImpositionSpec::default()).unwrap();
    run_seeded("history_scope_walk", 6, |seed, rng| {
        let mut pdf = QuireSession::new();
        pdf.import_pdf(Some("walk.pdf"), pdf_bytes.clone()).unwrap();
        for (label, mut session) in [("epub", epub_session(seed)), ("pdf", pdf)] {
            for step in 0..STEPS {
                let ctx = format!("{label} step {step}");
                let version = session.state_version();
                let depth = (session.undo_depth(), session.redo_depth());
                let state = canonical(&session);
                let facts = node_facts(&session);
                let structure = session.inspect_structure(0, 0).unwrap();
                let roll = rng.range(10);
                let command = match roll {
                    0 => CoreCommand::Undo,
                    1 => CoreCommand::Redo,
                    _ => random_command(rng, &session),
                };
                let described = format!("{command:?}");
                match session.execute(command) {
                    Err(_) => {
                        assert_eq!(session.state_version(), version, "{ctx}: {described}");
                        assert_eq!((session.undo_depth(), session.redo_depth()), depth, "{ctx}");
                        assert_eq!(
                            canonical(&session),
                            state,
                            "{ctx}: failed {described} mutated"
                        );
                    }
                    Ok(CoreOutput::Undone(rep)) => {
                        assert_eq!(Some(&rep.scope), structure.undo_scope.as_ref(), "{ctx}");
                        let undone = node_facts(&session);
                        assert_scope_covers(&rep.scope, &facts, &undone, &ctx);
                        let CoreOutput::Redone(redo) = session.execute(CoreCommand::Redo).unwrap()
                        else {
                            panic!("{ctx}: redo output");
                        };
                        assert_eq!(redo.scope, rep.scope, "{ctx}: redo scope");
                        assert_eq!(canonical(&session), state, "{ctx}: redo after undo differs");
                        if rng.bool_pct(50) {
                            session.execute(CoreCommand::Undo).unwrap();
                        }
                    }
                    Ok(CoreOutput::Redone(rep)) => {
                        assert_eq!(Some(&rep.scope), structure.redo_scope.as_ref(), "{ctx}");
                        assert_scope_covers(&rep.scope, &facts, &node_facts(&session), &ctx);
                    }
                    Ok(_) => {
                        if canonical(&session) != state {
                            let after = session.inspect_structure(0, 0).unwrap();
                            assert_eq!(after.redo_depth, 0, "{ctx}: {described} kept redo");
                            let Some(scope) = after.undo_scope else {
                                panic!("{ctx}: {described} changed the project without history");
                            };
                            assert_scope_covers(&scope, &facts, &node_facts(&session), &ctx);
                        }
                    }
                }
                if let Err(err) = session.project().unwrap().validate() {
                    panic!("{ctx}: project invalid after {described}: {err}");
                }
            }
        }
    });
}

/// The label core derives for every untitled chapter, in reading order: its ordinal counts the
/// `Chapter` nodes before it and nothing else.
fn expected_chapter_labels(
    nodes: &[LiteraryNode],
    lang: Option<&str>,
    chapters_seen: &mut usize,
    out: &mut Vec<(NodeId, String)>,
) {
    for node in nodes {
        if node.kind == NodeKind::Chapter {
            *chapters_seen += 1;
            if node.title.trim().is_empty() {
                out.push((
                    node.id,
                    quire_core::model::work::localized_untitled_label(
                        lang,
                        NodeKind::Chapter,
                        *chapters_seen,
                    ),
                ));
            }
        }
        expected_chapter_labels(&node.children, lang, chapters_seen, out);
    }
}

fn tree_display_titles(
    nodes: &[quire_core::session::NodeSummary],
    out: &mut std::collections::HashMap<NodeId, Option<String>>,
) {
    for n in nodes {
        out.insert(n.id, n.display_title.clone());
        tree_display_titles(&n.children, out);
    }
}

fn zip_text(bytes: &[u8], wanted: impl Fn(&str) -> bool) -> String {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("zip");
    let mut text = String::new();
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).unwrap();
        if file.name().is_ok_and(|name| wanted(&name)) {
            file.read_to_string(&mut text).unwrap();
        }
    }
    text
}

/// Each label appears in `text`, in reading order, as a whole label (not a prefix of a
/// longer number).
fn assert_labels_in_order(text: &str, labels: &[(NodeId, String)], surface: &str) {
    let mut from = 0;
    for (id, label) in labels {
        let hit = text[from..]
            .match_indices(label.as_str())
            .map(|(i, _)| from + i)
            .find(|&i| {
                !text[i + label.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
            })
            .unwrap_or_else(|| panic!("{surface}: {label} for node {} not found in order", id.0));
        from = hit + label.len();
    }
}

/// An untitled chapter is numbered among chapters only: its ordinal is 1 + the number of earlier
/// `Chapter` nodes in reading order, whatever front matter, back matter, or containers sit
/// between them. The structure tree, chapter reader, EPUB navigation, and Typst source all show
/// the label core derives, so no surface counts differently.
#[test]
fn untitled_chapter_ordinal_counts_only_earlier_chapters_on_every_surface_property() {
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::testkit::{SeededRng, run_seeded};

    fn gen_nodes(rng: &mut SeededRng, next: &mut u32, depth: usize, out: &mut Vec<LiteraryNode>) {
        let count = 1 + rng.range(if depth == 0 { 7 } else { 3 });
        for _ in 0..count {
            let id = NodeId(*next);
            *next += 1;
            let roll = rng.range(10);
            let kind = match roll {
                0 => NodeKind::FrontMatter,
                1 => NodeKind::BackMatter,
                2 if depth == 0 => NodeKind::Part,
                3 if depth == 0 => *rng.choose(&[NodeKind::Book, NodeKind::Volume]),
                _ => NodeKind::Chapter,
            };
            let title = if rng.bool_pct(50) {
                String::new()
            } else {
                format!("Named {}", id.0)
            };
            let mut node = LiteraryNode {
                id,
                kind,
                title,
                blocks: Vec::new(),
                children: Vec::new(),
            };
            if matches!(kind, NodeKind::Part | NodeKind::Book | NodeKind::Volume) {
                gen_nodes(rng, next, depth + 1, &mut node.children);
            } else {
                node.blocks = vec![Block::paragraph(vec![Inline::Text(format!(
                    "Prose of node {}.",
                    id.0
                ))])];
            }
            out.push(node);
        }
    }

    run_seeded("untitled-chapter-ordinals", 24, |_seed, rng| {
        let mut tree = Vec::new();
        let mut next = 1u32;
        gen_nodes(rng, &mut next, 0, &mut tree);
        let lang = rng
            .choose(&[None, Some("en"), Some("pt-BR"), Some("de")])
            .map(str::to_string);
        let work = Work {
            metadata: WorkMetadata {
                title: "Ordinals".into(),
                language: lang.clone(),
                ..Default::default()
            },
            tree,
            next_node_id: Some(next),
            ..Default::default()
        };
        let mut expected = Vec::new();
        expected_chapter_labels(&work.tree, work.effective_language(), &mut 0, &mut expected);

        // Core derivation.
        let resolved = work.resolved_titles();
        for (id, label) in &expected {
            assert_eq!(
                resolved.get(id),
                Some(label),
                "resolved_titles node {}",
                id.0
            );
        }

        let mut sess = common::make_session(work.clone(), false).unwrap();

        // Structure tree and chapter reader.
        let report = sess.inspect_structure(0, 1000).unwrap();
        let mut shown = std::collections::HashMap::new();
        tree_display_titles(&report.tree, &mut shown);
        for (id, label) in &expected {
            assert_eq!(
                shown.get(id),
                Some(&Some(label.clone())),
                "tree node {}",
                id.0
            );
            let view = sess.read_chapter(*id, 0, 10).unwrap();
            assert_eq!(
                view.display_title.as_ref(),
                Some(label),
                "read_chapter node {}",
                id.0
            );
        }

        // EPUB navigation and the Typst source.
        let epub = sess
            .export_manuscript(&ExportManuscriptArgs::new(ExportManuscriptFormat::Epub))
            .expect("export epub");
        let nav = zip_text(&epub.bytes, |name| name.ends_with("nav.xhtml"));
        assert_labels_in_order(&nav, &expected, "epub nav");
        let bundle = sess
            .export_manuscript(&ExportManuscriptArgs::new(
                ExportManuscriptFormat::TypstBundle,
            ))
            .expect("export typst bundle");
        let typst = zip_text(&bundle.bytes, |name| name.ends_with(".typ"));
        assert_labels_in_order(&typst, &expected, "typst source");
    });
}

/// Titles that name front or back matter import as matter: Prologue and Copyright before the
/// story, Epilogue, Afterword, and About the Author after it, in any case, alone or followed by
/// `:` or `.` and a subtitle, and never when the name is only part of a longer title. An untitled
/// chapter after them is numbered among chapters only, so the first one is "Chapter 1" in the
/// structure tree, the chapter reader, the EPUB navigation, the Typst source, the typeset pages,
/// and a Markdown export that imports back with the same kinds.
#[test]
fn named_matter_titles_import_as_matter_and_leave_chapter_numbers_to_chapters_property() {
    use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
    use quire_core::importer::{Importer, MarkdownImporter};
    use quire_core::testkit::run_seeded;
    use quire_core::typeset::{compile_document_with_library, new_library};

    const TITLES: &[(&str, NodeKind)] = &[
        ("Prologue", NodeKind::FrontMatter),
        ("PROLOGUE", NodeKind::FrontMatter),
        ("Prologue: The Storm", NodeKind::FrontMatter),
        ("prologue. Before", NodeKind::FrontMatter),
        ("Copyright", NodeKind::FrontMatter),
        ("Epilogue", NodeKind::BackMatter),
        ("Epilogue: After", NodeKind::BackMatter),
        ("Afterword", NodeKind::BackMatter),
        ("About the Author", NodeKind::BackMatter),
        ("About the Author. Notes", NodeKind::BackMatter),
        ("The Prologue Problem", NodeKind::Chapter),
        ("Prologues", NodeKind::Chapter),
        ("Epilogue Two", NodeKind::Chapter),
        ("Afterwords and Echoes", NodeKind::Chapter),
        ("Harbor", NodeKind::Chapter),
        ("", NodeKind::Chapter),
    ];
    let fonts = common::load_test_font();
    let library = new_library();
    let laid_out = |sess: &QuireSession| -> String {
        let fonts = fonts.as_ref().expect("fonts");
        let project = sess.project().unwrap();
        let book = project.volume(1).unwrap();
        let (doc, _, _) = compile_document_with_library(
            project.work().unwrap(),
            book,
            fonts,
            &library,
            &AssetStore::default(),
            &project.image_overrides,
            &book.imposition,
        )
        .expect("compile");
        doc.pages()
            .iter()
            .flat_map(|p| common::extract_frame_lines(&p.frame, 0.0, 10_000.0))
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // Every eighth case also typesets the book, which is the slow surface.
    let mut case = 0usize;
    run_seeded("named-matter-titles", 24, |_seed, rng| {
        let count = 2 + rng.range(6);
        let picks: Vec<(&str, NodeKind)> = (0..count).map(|_| *rng.choose(TITLES)).collect();
        let mut md = String::new();
        for (k, (title, _)) in picks.iter().enumerate() {
            md.push_str(&format!("# {title}\n\nProse of section {k}.\n\n"));
        }
        let work = MarkdownImporter.import(md.as_bytes()).expect("import");
        let kinds: Vec<(String, NodeKind)> = work
            .tree
            .iter()
            .map(|n| (n.title.clone(), n.kind))
            .collect();
        let expected_kinds: Vec<(String, NodeKind)> =
            picks.iter().map(|(t, k)| (t.to_string(), *k)).collect();
        assert_eq!(kinds, expected_kinds, "{md}");
        let mut expected = Vec::new();
        expected_chapter_labels(&work.tree, work.effective_language(), &mut 0, &mut expected);
        let first_untitled = picks.iter().position(|(t, _)| t.is_empty());
        if let Some(first) = first_untitled {
            let chapters_before = picks[..first]
                .iter()
                .filter(|(_, k)| *k == NodeKind::Chapter)
                .count();
            assert_eq!(expected[0].1, format!("Chapter {}", chapters_before + 1));
        }

        let resolved = work.resolved_titles();
        for (id, label) in &expected {
            assert_eq!(resolved.get(id), Some(label), "resolved_titles {md}");
        }
        let mut sess = common::make_session(work.clone(), false).unwrap();
        let report = sess.inspect_structure(0, 1000).unwrap();
        let mut shown = std::collections::HashMap::new();
        tree_display_titles(&report.tree, &mut shown);
        for (id, label) in &expected {
            assert_eq!(shown.get(id), Some(&Some(label.clone())), "tree {md}");
            let view = sess.read_chapter(*id, 0, 10).unwrap();
            assert_eq!(view.display_title.as_ref(), Some(label), "reader {md}");
        }
        let epub = sess
            .export_manuscript(&ExportManuscriptArgs::new(ExportManuscriptFormat::Epub))
            .expect("export epub");
        let nav = zip_text(&epub.bytes, |name| name.ends_with("nav.xhtml"));
        assert_labels_in_order(&nav, &expected, "epub nav");
        let bundle = sess
            .export_manuscript(&ExportManuscriptArgs::new(
                ExportManuscriptFormat::TypstBundle,
            ))
            .expect("export typst bundle");
        let typst = zip_text(&bundle.bytes, |name| name.ends_with(".typ"));
        assert_labels_in_order(&typst, &expected, "typst source");
        if fonts.is_some() && case.is_multiple_of(8) {
            assert_labels_in_order(&laid_out(&sess), &expected, "typeset pages");
        }
        case += 1;

        // A Markdown export imports back with the same kinds, so the numbering holds too. A
        // short Copyright page is auto-excluded boilerplate and stays out of the export.
        let md_out = sess
            .export_manuscript(&ExportManuscriptArgs::new(ExportManuscriptFormat::Markdown))
            .expect("export markdown");
        let back = MarkdownImporter.import(&md_out.bytes).expect("reimport");
        let back_kinds: Vec<(String, NodeKind)> = back
            .tree
            .iter()
            .map(|n| (n.title.clone(), n.kind))
            .collect();
        let exported_kinds: Vec<(String, NodeKind)> = work
            .tree
            .iter()
            .filter(|n| !quire_core::model::work::is_auto_excluded_boilerplate(n))
            .map(|n| (n.title.clone(), n.kind))
            .collect();
        assert_eq!(
            back_kinds,
            exported_kinds,
            "{}",
            String::from_utf8_lossy(&md_out.bytes)
        );
    });
}

/// The structure report explains every node left out of the default volume: each one is a
/// boilerplate candidate with a reason, and the default volume holds exactly the other nodes. A
/// half title or title page is marked to be skipped when every listed node is left out in one
/// go, and a printed one is never listed. The node shapes cover the boilerplate titles and texts,
/// short and long, with and without an image, under every top-level kind.
#[test]
fn every_node_left_out_of_the_default_volume_is_listed_with_a_reason() {
    use quire_core::model::AssetId;
    use quire_core::testkit::run_seeded;

    const TITLES: &[&str] = &[
        "Copyright",
        "Imprint",
        "Title Page",
        "Half Title",
        "Cover",
        "Contents",
        "Transcriber's Note",
        "Notes",
        "Information",
        "Image Wrapper: plate01",
        "The Project Gutenberg License",
        "Dedication",
        "Preface",
        "Harbor",
        "",
    ];
    const TEXTS: &[&str] = &[
        "",
        "Copyright 2026 Ann Author. All rights reserved.",
        "Published by Harbor Press.",
        "ISBN 978-0-00-000000-0",
        "Ebook from a scraper site.",
        "Previous index next",
        "Minor errors were corrected by the transcriber.",
        "THE FULL PROJECT GUTENBERG LICENSE applies.",
        "For my mother.",
        "The wind came off the water and found every open door along the quay that night.",
    ];
    const KINDS: &[NodeKind] = &[
        NodeKind::FrontMatter,
        NodeKind::Chapter,
        NodeKind::BackMatter,
    ];

    run_seeded("boilerplate-listed", 64, |_seed, rng| {
        let count = 1 + rng.range(8);
        let tree: Vec<LiteraryNode> = (0..count)
            .map(|i| {
                let mut blocks = Vec::new();
                let text = rng.choose(TEXTS).to_string();
                if !text.is_empty() {
                    let repeat = if rng.range(4) == 0 { 4 } else { 1 };
                    blocks.push(Block::paragraph(vec![Inline::Text(
                        vec![text; repeat].join(" "),
                    )]));
                }
                if rng.range(4) == 0 {
                    blocks.push(Block::Image {
                        asset_id: AssetId(format!("plate{i}")),
                        alt: String::new(),
                        caption: None,
                    });
                }
                LiteraryNode {
                    id: NodeId(i as u32 + 1),
                    kind: *rng.choose(KINDS),
                    title: rng.choose(TITLES).to_string(),
                    blocks,
                    children: Vec::new(),
                }
            })
            .collect();
        let work = Work {
            metadata: WorkMetadata {
                title: "Shapes".into(),
                ..Default::default()
            },
            tree,
            ..Default::default()
        };
        let kept = work.default_book_node_ids();
        let shapes: Vec<(String, NodeKind, String)> = work
            .tree
            .iter()
            .map(|n| {
                (
                    n.title.clone(),
                    n.kind,
                    n.blocks.iter().map(Block::plain_text).collect(),
                )
            })
            .collect();
        let sess = common::make_session(work.clone(), false).unwrap();
        let report = sess.inspect_structure(0, 1000).unwrap();
        for node in &work.tree {
            let listed = report
                .boilerplate_candidates
                .iter()
                .find(|c| c.node_id == node.id);
            let title_page = matches!(node.title.as_str(), "Half Title" | "Title Page");
            if let Some(candidate) = listed {
                assert_eq!(candidate.skip_in_bulk_exclusion, title_page, "{shapes:?}");
            }
            if kept.contains(&node.id) {
                assert!(
                    !title_page || listed.is_none(),
                    "printed {:?} is listed as left out: {shapes:?}",
                    node.title
                );
                continue;
            }
            assert!(
                listed.is_some_and(|c| !c.reason.is_empty()),
                "{:?} is left out without a reason: {shapes:?}",
                node.title
            );
        }
        let volume = &report.volumes[0];
        let in_volume = if volume.node_ids.is_empty() {
            work.default_book_node_ids()
        } else {
            volume.node_ids.clone()
        };
        assert_eq!(in_volume, kept, "{shapes:?}");
        assert_eq!(volume.node_count, kept.len(), "{shapes:?}");
    });
}

/// For any mix of title pages and other boilerplate, put back any of them, then leave out every
/// listed node that the bulk exclusion may take, as the ribbon button and an agent on MCP do: a
/// title page put back stays in its book, and the report never lists it as left out.
#[test]
fn leaving_out_all_listed_boilerplate_keeps_the_title_pages_put_back() {
    use quire_core::command::{CoreCommand, OrganizeLiteraryCommand};
    use quire_core::testkit::run_seeded;

    const SHAPES: &[(&str, &str)] = &[
        ("Title Page", "Harbor"),
        ("Half Title", ""),
        ("Title Page", ""),
        (
            "Copyright",
            "Copyright 2026 Ann Author. All rights reserved.",
        ),
        ("Contents", "Harbor Quay"),
        ("Cover", ""),
    ];
    let story = "The wind came off the water and found every open door along the quay.";
    run_seeded("boilerplate-put-back", 48, |_seed, rng| {
        let mut tree: Vec<LiteraryNode> = (0..1 + rng.range(5))
            .map(|i| {
                let (title, text) = *rng.choose(SHAPES);
                LiteraryNode {
                    id: NodeId(i as u32 + 1),
                    kind: NodeKind::FrontMatter,
                    title: title.into(),
                    blocks: if text.is_empty() {
                        Vec::new()
                    } else {
                        vec![Block::paragraph(vec![Inline::Text(text.into())])]
                    },
                    children: Vec::new(),
                }
            })
            .collect();
        let next = tree.len() as u32 + 1;
        tree.push(LiteraryNode {
            id: NodeId(next),
            kind: NodeKind::Chapter,
            title: "Harbor".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text(story.into())])],
            children: Vec::new(),
        });
        let titles: Vec<String> = tree.iter().map(|n| n.title.clone()).collect();
        let work = Work {
            metadata: WorkMetadata {
                title: "Shapes".into(),
                ..Default::default()
            },
            tree,
            ..Default::default()
        };
        let mut sess = common::make_session(work, false).unwrap();
        let exclude = |sess: &mut QuireSession, id: NodeId, excluded: bool| {
            sess.execute(CoreCommand::OrganizeLiterary(
                OrganizeLiteraryCommand::Update {
                    node_id: id,
                    title: None,
                    kind: None,
                    excluded: Some(excluded),
                },
            ))
            .unwrap();
        };
        let printed = |sess: &QuireSession| -> Vec<NodeId> {
            let report = sess.inspect_structure(0, 1000).unwrap();
            report
                .volumes
                .iter()
                .flat_map(|v| v.node_ids.clone())
                .collect()
        };
        let mut put_back = Vec::new();
        for id in (1..=titles.len() as u32).map(NodeId) {
            if !printed(&sess).contains(&id) && rng.range(2) == 0 {
                exclude(&mut sess, id, false);
                put_back.push(id);
            }
        }
        let report = sess.inspect_structure(0, 1000).unwrap();
        let title_pages_back: Vec<NodeId> = put_back
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    titles[id.0 as usize - 1].as_str(),
                    "Title Page" | "Half Title"
                )
            })
            .collect();
        for id in &title_pages_back {
            assert!(
                report
                    .boilerplate_candidates
                    .iter()
                    .all(|c| c.node_id != *id),
                "{titles:?}: a title page put back is listed as left out"
            );
        }
        for candidate in &report.boilerplate_candidates {
            if !candidate.skip_in_bulk_exclusion && printed(&sess).contains(&candidate.node_id) {
                exclude(&mut sess, candidate.node_id, true);
            }
        }
        let after = printed(&sess);
        for id in &title_pages_back {
            assert!(
                after.contains(id),
                "{titles:?}: put back {id:?} was left out again"
            );
        }
    });
}

/// An imported Copyright page under fifteen words with no image is front matter, stays out of
/// the default volume, and the structure report says why. A longer one stays in.
#[test]
fn a_short_imported_copyright_page_is_left_out_and_the_report_says_why() {
    use quire_core::importer::{Importer, MarkdownImporter};

    let short = "Copyright 2026 Ann Author. All rights reserved.";
    let long = "Copyright 2026 Ann Author. All rights reserved. No part of this book may be \
                reproduced in any form without written permission from the publisher.";
    let story = "The wind came off the water and found every open door along the quay.";
    for (body, excluded) in [(short, true), (long, false)] {
        let md = format!("# Copyright\n\n{body}\n\n# Harbor\n\n{story}\n\n# Quay\n\n{story}\n");
        let work = MarkdownImporter.import(md.as_bytes()).expect("import");
        let copyright = work
            .tree
            .iter()
            .find(|n| n.title == "Copyright")
            .expect("copyright node");
        assert_eq!(copyright.kind, NodeKind::FrontMatter, "{md}");
        let sess = common::make_session(work.clone(), false).unwrap();
        let report = sess.inspect_structure(0, 1000).unwrap();
        let listed = report
            .boilerplate_candidates
            .iter()
            .find(|c| c.node_id == copyright.id);
        assert_eq!(
            work.default_book_node_ids().contains(&copyright.id),
            !excluded,
            "{md}"
        );
        assert_eq!(
            report.volumes[0].node_count,
            if excluded { 2 } else { 3 },
            "{md}"
        );
        if excluded {
            let listed = listed.expect("the report lists the excluded page");
            assert_eq!(listed.kind, NodeKind::FrontMatter);
            assert!(listed.reason.contains("front-matter"), "{}", listed.reason);
        } else {
            assert!(listed.is_none(), "{md}");
        }
    }
}

#[test]
fn compiled_structured_warnings_order_is_identical_after_imposition_refresh_and_undo_redo() {
    use quire_core::session::ImpositionPatch;
    use quire_core::testkit::run_seeded;

    // Build a small book with BOTH non-imposition warnings (OuterMarginsNarrow, StaticIndexPages,
    // UnassignedChapters) and imposition-dependent warnings so any ordering drift between fresh
    // compile and `refresh_imposition_diagnostics` / undo-all + redo-all is caught immediately.
    let index_entries = (1..=10)
        .map(|i| Block::paragraph(vec![Inline::Text(format!("Topic {i}, bm7.{i}"))]))
        .collect();
    let work = Work {
        metadata: WorkMetadata {
            title: "Deterministic Warning Order".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter One".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "The quick brown fox jumps over the lazy dog. ".repeat(140),
                )])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::BackMatter,
                title: "Index".into(),
                blocks: index_entries,
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Chapter,
                title: "Omitted Chapter".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Omitted from manual split to emit UnassignedChapters.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };

    run_seeded("warning_order_undo_redo", 12, |_seed, rng| {
        let Some(mut sess) = common::make_session(work.clone(), true) else {
            return;
        };
        // Narrow margins (OuterMarginsNarrow) + partial split omitting node 3 (UnassignedChapters).
        sess.set_physical_splits(vec![PhysicalSplitSpec {
            title: "Main".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1), NodeId(2)],
            include_toc: None,
            toc: None,
        }])
        .unwrap();
        sess.set_typography(
            1,
            TypographyPatch {
                margin_inner_mm: Some(5.0),
                margin_outer_mm: Some(4.0),
                // A fixed page, so a fold change refreshes the warnings without a new layout.
                page_size: Some(quire_core::model::PageSizeMode::Fixed),
                ..Default::default()
            },
        )
        .unwrap();
        sess.set_imposition(
            1,
            ImpositionPatch {
                format: Some(quire_core::impose::ImpositionFormat::Quarto),
                sheets_per_signature: Some(1),
                balance_signatures: Some(false),
                paper_caliper_mm: Some(0.38),
                ..Default::default()
            },
        )
        .unwrap();

        let fresh = sess.compile_and_inspect(1).unwrap();
        let baseline_warnings = sess
            .get_volume_settings(1)
            .unwrap()
            .compiled_structured_warnings
            .expect("compiled warnings");
        assert_eq!(fresh.structured_warnings, baseline_warnings);
        assert!(
            baseline_warnings.len() >= 4,
            "expected both non-imposition and imposition warnings, got: {baseline_warnings:?}"
        );

        // Apply a seeded sequence of imposition edits (refreshing diagnostics in place without
        // recompiling), then undo all of them and redo all of them.
        let mut applied = 0usize;
        for _ in 0..4 {
            let patch = ImpositionPatch {
                format: Some(if rng.bool_pct(50) {
                    quire_core::impose::ImpositionFormat::Folio
                } else {
                    quire_core::impose::ImpositionFormat::Quarto
                }),
                sheets_per_signature: Some(1 + rng.range(4)),
                balance_signatures: Some(rng.bool_pct(50)),
                ..Default::default()
            };
            let prev_depth = sess.undo_depth();
            sess.set_imposition(1, patch).unwrap();
            if sess.undo_depth() > prev_depth {
                applied += 1;
            }
        }
        let after_edits = sess
            .get_volume_settings(1)
            .unwrap()
            .compiled_structured_warnings
            .expect("refreshed warnings after imposition edits");

        for _ in 0..applied {
            sess.undo().unwrap();
        }
        let after_undo_all = sess.compile_and_inspect(1).unwrap().structured_warnings;
        assert_eq!(
            after_undo_all, baseline_warnings,
            "undo-all must reproduce exact baseline warning order"
        );

        for _ in 0..applied {
            sess.redo().unwrap();
        }
        let fresh_after_redo = sess.compile_and_inspect(1).unwrap().structured_warnings;
        assert_eq!(
            after_edits, fresh_after_redo,
            "in-place refreshed imposition warnings must match fresh compile order after redo-all"
        );
    });
}

#[test]
fn deliberately_excluded_chapters_do_not_raise_unassigned_chapter_warnings() {
    use quire_core::diagnostics::WarningDetail;

    let is_unassigned = |w: &quire_core::diagnostics::StructuredWarning| {
        matches!(w.detail, Some(WarningDetail::UnassignedChapters { .. }))
    };

    let Some(mut sess) = common::make_session(make_flat_work(4, 120), true) else {
        return;
    };

    // 1. Deliberately excluding Chapter 2 via `update_node` must NOT emit UnassignedChapters
    //    in `inspect_structure`, `compile_and_inspect`, `preview_auto_splits`, or `auto_split_volumes`.
    sess.update_node(NodeId(2), None, None, Some(true))
        .expect("exclude chapter 2");

    let structure = sess.inspect_structure(0, 20).unwrap();
    assert!(
        !structure.structured_warnings.iter().any(is_unassigned),
        "deliberately excluded chapter must not warn in inspect_structure: {:?}",
        structure.structured_warnings
    );

    let diag = sess.compile_and_inspect(1).unwrap();
    assert!(
        !diag.structured_warnings.iter().any(is_unassigned),
        "deliberately excluded chapter must not warn in compile_and_inspect: {:?}",
        diag.structured_warnings
    );

    let auto_preview = sess
        .preview_auto_splits(None, 50, None, None, false)
        .expect("preview auto splits");
    assert!(
        auto_preview
            .volumes
            .iter()
            .all(|v| v.warnings.iter().all(|w| !w.contains("skips"))),
        "auto-split preview must not warn about deliberately excluded chapter: {:?}",
        auto_preview.volumes
    );

    let auto_applied = sess
        .auto_split_volumes(None, 50, None, None, false)
        .expect("auto split volumes");
    assert!(
        auto_applied
            .iter()
            .all(|v| v.warnings.iter().all(|w| !w.contains("skips"))),
        "auto_split_volumes must not warn about deliberately excluded chapter: {:?}",
        auto_applied
    );
    let post_auto_structure = sess.inspect_structure(0, 20).unwrap();
    assert!(
        !post_auto_structure
            .structured_warnings
            .iter()
            .any(is_unassigned),
        "deliberately excluded chapter must stay quiet after auto_split_volumes: {:?}",
        post_auto_structure.structured_warnings
    );

    // 2. Genuinely omitting an included chapter (Chapter 4) in a manual split MUST still warn,
    //    and report only NodeId(4) (not deliberately excluded NodeId(2)).
    sess.set_physical_splits(vec![PhysicalSplitSpec {
        title: "Partial".into(),
        subtitle: None,
        author_line: None,
        node_ids: vec![NodeId(1), NodeId(3)],
        include_toc: None,
        toc: None,
    }])
    .expect("set manual partial split");

    let partial_structure = sess.inspect_structure(0, 20).unwrap();
    let unassigned_warn = partial_structure
        .structured_warnings
        .iter()
        .find(|w| is_unassigned(w))
        .expect("genuinely omitted included chapter 4 must still emit UnassignedChapters");
    assert!(
        unassigned_warn.message.contains("4") && !unassigned_warn.message.contains("2"),
        "UnassignedChapters must name only omitted chapter 4, not excluded chapter 2: {}",
        unassigned_warn.message
    );

    let partial_diag = sess.compile_and_inspect(1).unwrap();
    assert!(
        partial_diag.structured_warnings.iter().any(is_unassigned),
        "compile_and_inspect must still emit UnassignedChapters for genuinely omitted chapter 4"
    );

    // 3. Undoing restores the clean state with zero unassigned warnings.
    sess.undo().expect("undo partial split");
    let after_undo = sess.inspect_structure(0, 20).unwrap();
    assert!(!after_undo.structured_warnings.iter().any(is_unassigned));
}

#[test]
fn edit_block_invalid_markup_returns_typed_error_reason_and_detail() {
    use quire_core::edit::TextFormat;
    use quire_core::error::{ErrorCode, ErrorReason, MarkupErrorDetail};

    let mut sess = common::make_session(make_flat_work(1, 20), false).unwrap();
    let err = sess
        .edit_block_with(
            NodeId(1),
            0,
            Some("Hello <i>unclosed".into()),
            TextFormat::Markup,
            None,
        )
        .expect_err("invalid inline markup must fail");
    let structured = err.to_structured();
    assert_eq!(structured.code, ErrorCode::InvalidInput);
    assert_eq!(structured.reason, Some(ErrorReason::InvalidInlineMarkup));
    assert_eq!(
        structured.markup,
        Some(MarkupErrorDetail::UnclosedTag {
            tag: "<i>".into(),
            expected: "</i>".into(),
        })
    );
}

/// `archive` with its manifest's `version` replaced, as a hand-edited file would carry it.
fn with_manifest_version(archive: &[u8], version: &str) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut src = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..src.len() {
        let mut entry = src.by_index(i).unwrap();
        let name = entry.name().unwrap().to_string();
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).unwrap();
        if name == "project.json" {
            let mut manifest: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            manifest["version"] = version.into();
            bytes = serde_json::to_vec(&manifest).unwrap();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn page_number_start_node_lifecycle_reset_and_preset_scrubbing() {
    use quire_core::export::{ApplyPresetArgs, ExportPresetArgs};
    use quire_core::model::{PageNumberPosition, PageNumberStart};
    use quire_core::session::TypographyPatch;

    let work = Work {
        metadata: WorkMetadata {
            title: "Numbering Lifecycle".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Part,
                title: "Part One".into(),
                blocks: Vec::new(),
                children: vec![
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Prologue".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("Intro.".into())])],
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(3),
                        kind: NodeKind::Chapter,
                        title: "Chapter 1".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text("First body.".into())])],
                        children: Vec::new(),
                    },
                ],
            },
            LiteraryNode {
                id: NodeId(4),
                kind: NodeKind::Part,
                title: "Part Two".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Part intro.".into())])],
                children: vec![LiteraryNode {
                    id: NodeId(5),
                    kind: NodeKind::Chapter,
                    title: "Chapter 2".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text("Second body.".into())])],
                    children: Vec::new(),
                }],
            },
        ],
        next_node_id: Some(6),
        ..Default::default()
    };

    let mut sess = common::make_session(work, false).unwrap();

    // Reject unknown node_id and blockless divider container node_id.
    assert!(matches!(
        sess.set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter {
                    node_id: NodeId(999),
                }),
                ..Default::default()
            }
        ),
        Err(SessionError::NodeNotFound(999))
    ));
    assert!(matches!(
        sess.set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(1) }),
                ..Default::default()
            }
        ),
        Err(SessionError::InvalidInput(_))
    ));

    // Select specific chapter NodeId(3), custom size & first number.
    sess.set_typography(
        1,
        TypographyPatch {
            page_number_position: Some(PageNumberPosition::TopOuter),
            page_number_size_pt: Some(10.5),
            page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(3) }),
            page_number_first: Some(241),
            ..Default::default()
        },
    )
    .expect("valid chapter anchor");
    let view = sess.get_volume_settings(1).unwrap();
    for field in [
        "page_number_position",
        "page_number_size_pt",
        "page_number_start",
        "page_number_first",
    ] {
        assert!(
            view.non_default.typography.iter().any(|f| f == field),
            "expected {field} in non_default.typography: {:?}",
            view.non_default.typography
        );
    }

    // Export preset scrubs Chapter { node_id: 3 } to FirstChapter and does not carry page_number_first.
    let exported = sess
        .export_preset(&ExportPresetArgs {
            volume_id: Some(1),
            name: Some("Craft".into()),
            description: None,
            include_direction: false,
        })
        .expect("export preset");
    assert!(!exported.preset_json.contains("\"node_id\""));
    assert!(exported.preset_json.contains("\"first_chapter\""));
    assert!(!exported.preset_json.contains("241"));

    // Merging Chapter 1 (NodeId(3)) into Prologue (NodeId(2)) remaps the anchor cleanly.
    sess.merge_literary_with_previous(NodeId(3)).unwrap();
    assert_eq!(
        sess.project().unwrap().volumes[0].layout.page_number_start,
        PageNumberStart::Chapter { node_id: NodeId(2) }
    );
    sess.project()
        .unwrap()
        .validate()
        .expect("valid after merge");

    // Anchor on container with intro blocks (NodeId(4)), then deleting its only block empties
    // the container, removes it from vol.node_ids immediately (preserving saveability and
    // preventing descendant duplication before any ungroup), and degrades page_number_start.
    sess.set_typography(
        1,
        TypographyPatch {
            page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(4) }),
            ..Default::default()
        },
    )
    .unwrap();
    sess.delete_blocks(NodeId(4), &[0]).unwrap();
    assert_eq!(
        sess.project().unwrap().volumes[0].layout.page_number_start,
        PageNumberStart::FirstChapter
    );
    assert!(
        !sess.project().unwrap().volumes[0]
            .node_ids
            .contains(&NodeId(4)),
        "emptied container must leave vol.node_ids immediately so descendants do not duplicate"
    );
    sess.project()
        .unwrap()
        .validate()
        .expect("project must stay valid and saveable immediately after delete_blocks");
    let archive_after_delete = sess
        .export_project_archive()
        .expect("archive export must succeed immediately after delete_blocks");
    assert!(!archive_after_delete.is_empty());
    // Undo restores the intro block, container membership, and anchor cleanly.
    sess.undo().unwrap();
    assert!(
        sess.project().unwrap().volumes[0]
            .node_ids
            .contains(&NodeId(4))
    );
    assert_eq!(
        sess.project().unwrap().volumes[0].layout.page_number_start,
        PageNumberStart::Chapter { node_id: NodeId(4) }
    );
    sess.delete_blocks(NodeId(4), &[0]).unwrap();
    sess.ungroup_literary(NodeId(4)).unwrap();
    sess.project()
        .unwrap()
        .validate()
        .expect("valid after delete_blocks + ungroup");

    // Deleting the sole introductory block of a container that is the ONLY printed item in a
    // volume is rejected before mutating with WouldEmptyBook.
    let sole_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            title: "Part I".into(),
            kind: NodeKind::Part,
            blocks: vec![Block::paragraph(vec![Inline::Text("Sole intro.".into())])],
            children: vec![LiteraryNode {
                id: NodeId(2),
                title: "Excluded Child".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text("Child body.".into())])],
                children: Vec::new(),
            }],
        }],
        next_node_id: Some(3),
        ..Default::default()
    };
    let mut sole_sess = common::make_session(sole_work, false).unwrap();
    sole_sess
        .set_nodes_excluded(vec![NodeId(2)], true, None)
        .unwrap();
    let sole_err = sole_sess.delete_blocks(NodeId(1), &[0]).unwrap_err();
    assert!(
        matches!(
            sole_err,
            SessionError::Rejected {
                reason: quire_core::error::ErrorReason::WouldEmptyBook,
                ..
            }
        ),
        "must reject emptying sole printed container: {sole_err:?}"
    );
    sole_sess.project().unwrap().validate().unwrap();

    // Strict PageNumberStart JSON deserialization rejects extra fields on unit variants across
    // both WASM (`CoreCommand`) and Native.
    for bad_json in [
        r#"{"mode":"first_page","node_id":17}"#,
        r#"{"mode":"first_page","node_id":null}"#,
        r#"{"mode":"first_chapter","node_id":17}"#,
        r#"{"mode":"chapter"}"#,
    ] {
        assert!(
            serde_json::from_str::<PageNumberStart>(bad_json).is_err(),
            "PageNumberStart must reject invalid payload {bad_json}"
        );
    }

    // Foreign-volume numbering anchor assignment is rejected when another volume owns the chapter.
    let reg = quire_core::importer::ImporterRegistry::new().with_builtin_text_importers();
    let md = quire_core::importer::MarkdownImporter;
    let mut split_sess = QuireSession::new();
    split_sess
        .import_source(&md, b"# Chapter A\n\nAlpha.\n\n# Chapter B\n\nBeta.")
        .unwrap();
    split_sess
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    let foreign_err = split_sess
        .set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        matches!(foreign_err, SessionError::InvalidInput(ref m) if m.contains("belongs to volume 2")),
        "foreign-volume anchor must be rejected: {foreign_err:?}"
    );

    // Pagination estimator accounts for mandatory fresh-page promotion at the numbering anchor
    // under ChapterStart::SamePage.
    let mut est_sess = QuireSession::new();
    est_sess
        .import_source(&md, b"# One\n\nShort.\n\n# Two\n\nAlso short.")
        .unwrap();
    est_sess
        .set_typography(
            1,
            TypographyPatch {
                include_title_page: Some(false),
                include_end_page: Some(false),
                chapter_start: Some(quire_core::model::ChapterStart::SamePage),
                chapter_break_space_mm: Some(0.0),
                page_number_start: Some(PageNumberStart::FirstPage),
                ..Default::default()
            },
        )
        .unwrap();
    let impact = est_sess
        .preview_typography_impact(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                ..Default::default()
            },
            None,
        )
        .unwrap();
    assert!(
        impact.after_pages > impact.before_pages,
        "SamePage anchor break must add a page in pagination estimate: {impact:?}"
    );

    // Replace Source emits a structured PageNumberStartReset warning when the anchored chapter is
    // removed in the incoming manuscript.
    let mut rep_sess = QuireSession::new();
    rep_sess
        .import_source(
            &md,
            b"# Alpha\n\nFirst body.\n\n# Beta\n\nSecond body.\n\n# Gamma\n\nThird body.",
        )
        .unwrap();
    rep_sess
        .set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                page_number_first: Some(241),
                ..Default::default()
            },
        )
        .unwrap();
    let stage = rep_sess
        .stage_replace_manuscript(
            &reg,
            Some("rep.md"),
            b"# Alpha\n\nFirst body.\n\n# Gamma\n\nThird body.".to_vec(),
            quire_core::session::ReplaceManuscriptStageOptions::default(),
        )
        .unwrap();
    assert!(
        stage.structured_import_warnings.iter().any(|w| matches!(
            w.detail,
            Some(quire_core::diagnostics::WarningDetail::PageNumberStartReset { volume_id: 1, .. })
        )),
        "Replace Source must emit PageNumberStartReset when anchor disappears: {:?}",
        stage.structured_import_warnings
    );

    // Collapsing a second volume whose chapter WAS matched must NOT emit a false
    // PageNumberStartReset claiming the chapter was unmatched.
    let mut col_sess = QuireSession::new();
    col_sess
        .import_source(&md, b"# Alpha\n\nFirst body.\n\n# Beta\n\nSecond body.")
        .unwrap();
    col_sess
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Book 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Book 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    col_sess
        .set_typography(
            2,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                ..Default::default()
            },
        )
        .unwrap();
    let col_stage = col_sess
        .stage_replace_manuscript(
            &reg,
            Some("col.md"),
            b"# Beta\n\nSecond body.".to_vec(),
            quire_core::session::ReplaceManuscriptStageOptions::default(),
        )
        .unwrap();
    assert!(
        !col_stage
            .structured_import_warnings
            .iter()
            .any(|w| matches!(
                w.detail,
                Some(quire_core::diagnostics::WarningDetail::PageNumberStartReset { .. })
            )),
        "collapsing a matched volume must not emit false PageNumberStartReset: {:?}",
        col_stage.structured_import_warnings
    );

    // Deleting a Part introduction refreshes patterned subtitles (and rolls back if over 500 chars)
    // and redirects exclusion restoration anchors so excluded chapters return to the right book.
    let long_part_b = "B".repeat(180);
    let sub_work = Work {
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                title: "Part A".into(),
                kind: NodeKind::Part,
                blocks: vec![Block::paragraph(vec![Inline::Text("Intro A.".into())])],
                children: vec![LiteraryNode {
                    id: NodeId(2),
                    title: "Excluded A1".into(),
                    kind: NodeKind::Chapter,
                    blocks: vec![Block::paragraph(vec![Inline::Text("Child A1.".into())])],
                    children: Vec::new(),
                }],
            },
            LiteraryNode {
                id: NodeId(3),
                title: long_part_b.clone(),
                kind: NodeKind::Part,
                blocks: Vec::new(),
                children: vec![LiteraryNode {
                    id: NodeId(4),
                    title: "Body B1".into(),
                    kind: NodeKind::Chapter,
                    blocks: vec![Block::paragraph(vec![Inline::Text("Child B1.".into())])],
                    children: Vec::new(),
                }],
            },
        ],
        next_node_id: Some(5),
        ..Default::default()
    };
    let mut sub_sess = common::make_session(sub_work, false).unwrap();
    sub_sess
        .set_nodes_excluded(vec![NodeId(2)], true, None)
        .unwrap();
    sub_sess
        .execute(CoreCommand::SetPhysicalSplits(
            quire_core::command::PhysicalSplitsCommand::Explicit {
                splits: vec![PhysicalSplitSpec {
                    title: "Book".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(1), NodeId(4)],
                    include_toc: None,
                    toc: None,
                }],
                subtitle_pattern: Some("{volume} / {volume} / {volume}".into()),
                dry_run: false,
                expected_state_version: None,
            },
        ))
        .unwrap();
    // Deleting Part A's intro would expand the subtitle past 500 chars -> rejected & rolled back!
    assert!(sub_sess.delete_blocks(NodeId(1), &[0]).is_err());
    assert!(
        sub_sess.project().unwrap().volumes[0]
            .node_ids
            .contains(&NodeId(1))
    );
    let archive_ok = sub_sess.export_project_archive().unwrap();
    let mut reloaded = QuireSession::new();
    reloaded.load_project_archive(&archive_ok).unwrap();

    // With a valid `{volume}` subtitle pattern, deleting Part A's intro refreshes subtitle to B
    // and keeps the archive reopenable.
    sub_sess
        .execute(CoreCommand::SetPhysicalSplits(
            quire_core::command::PhysicalSplitsCommand::Explicit {
                splits: vec![PhysicalSplitSpec {
                    title: "Book".into(),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(1), NodeId(4)],
                    include_toc: None,
                    toc: None,
                }],
                subtitle_pattern: Some("{volume}".into()),
                dry_run: false,
                expected_state_version: None,
            },
        ))
        .unwrap();
    sub_sess.delete_blocks(NodeId(1), &[0]).unwrap();
    assert_eq!(
        sub_sess.project().unwrap().volumes[0].subtitle.as_deref(),
        Some(long_part_b.as_str())
    );
    let archive_refreshed = sub_sess.export_project_archive().unwrap();
    let mut reloaded2 = QuireSession::new();
    reloaded2.load_project_archive(&archive_refreshed).unwrap();

    // Exclusion anchor redirection: [A] / [B, P, C], exclude B (anchored to P), delete P's intro,
    // then restore B -> B must return to Book 2 ([A] / [B, C]), not Book 1!
    let anchor_work = Work {
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                title: "A".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text("A.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                title: "B".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text("B.".into())])],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                title: "P".into(),
                kind: NodeKind::Part,
                blocks: vec![Block::paragraph(vec![Inline::Text("Intro P.".into())])],
                children: vec![LiteraryNode {
                    id: NodeId(4),
                    title: "C".into(),
                    kind: NodeKind::Chapter,
                    blocks: vec![Block::paragraph(vec![Inline::Text("C.".into())])],
                    children: Vec::new(),
                }],
            },
        ],
        next_node_id: Some(5),
        ..Default::default()
    };
    let mut anchor_sess = common::make_session(anchor_work, false).unwrap();
    anchor_sess
        .set_physical_splits(vec![
            PhysicalSplitSpec {
                title: "Vol 1".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            PhysicalSplitSpec {
                title: "Vol 2".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2), NodeId(3), NodeId(4)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();
    anchor_sess
        .set_nodes_excluded(vec![NodeId(2)], true, None)
        .unwrap();
    anchor_sess.delete_blocks(NodeId(3), &[0]).unwrap();
    anchor_sess
        .set_nodes_excluded(vec![NodeId(2)], false, None)
        .unwrap();
    assert_eq!(
        anchor_sess.project().unwrap().volumes[0].node_ids,
        vec![NodeId(1)],
        "Book 1 must stay [A]"
    );
    assert_eq!(
        anchor_sess.project().unwrap().volumes[1].node_ids,
        vec![NodeId(2), NodeId(4)],
        "restored B must return to Book 2 alongside C"
    );

    // Reset settings restores all four page-numbering fields to defaults.
    sess.reset_settings(
        1,
        &[
            "page_number_position".into(),
            "page_number_size_pt".into(),
            "page_number_start".into(),
            "page_number_first".into(),
        ],
        &[],
        None,
    )
    .unwrap();
    let reset = &sess.project().unwrap().volumes[0].layout;
    assert_eq!(reset.page_number_position, PageNumberPosition::BottomCenter);
    assert_eq!(reset.page_number_size_pt, 8.5);
    assert_eq!(reset.page_number_start, PageNumberStart::FirstPage);
    assert_eq!(reset.page_number_first, 1);

    // Applying the exported preset preserves target volume's page_number_first while setting
    // portable position, size, and FirstChapter start.
    sess.set_typography(
        1,
        TypographyPatch {
            page_number_first: Some(101),
            ..Default::default()
        },
    )
    .unwrap();
    sess.apply_preset(&ApplyPresetArgs {
        preset_json: exported.preset_json,
        volume_id: Some(1),
        apply_direction: false,
    })
    .unwrap();
    let applied = &sess.project().unwrap().volumes[0].layout;
    assert_eq!(applied.page_number_position, PageNumberPosition::TopOuter);
    assert_eq!(applied.page_number_size_pt, 10.5);
    assert_eq!(applied.page_number_start, PageNumberStart::FirstChapter);
    assert_eq!(applied.page_number_first, 101);

    // Deleting the last introductory block of an anchored Part emits an observable
    // PageNumberAnchorRemoved warning, and ungrouping an anchored container does the same.
    let mut part_warn_work = make_flat_work(1, 5);
    part_warn_work.tree = vec![
        LiteraryNode {
            id: NodeId(1),
            title: "Prologue".into(),
            kind: NodeKind::Chapter,
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Prologue prose.".into(),
            )])],
            children: Vec::new(),
        },
        LiteraryNode {
            id: NodeId(2),
            title: "Part II".into(),
            kind: NodeKind::Part,
            blocks: vec![Block::paragraph(vec![Inline::Text("Intro prose.".into())])],
            children: vec![LiteraryNode {
                id: NodeId(3),
                title: "Chapter 2".into(),
                kind: NodeKind::Chapter,
                blocks: vec![Block::paragraph(vec![Inline::Text("Body prose.".into())])],
                children: Vec::new(),
            }],
        },
    ];
    let mut warn_sess = common::make_session(part_warn_work.clone(), false).unwrap();
    warn_sess
        .set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                ..Default::default()
            },
        )
        .unwrap();
    let del_out = warn_sess
        .execute(CoreCommand::EditText(
            quire_core::command::EditTextCommand::DeleteBlocks {
                node_id: NodeId(2),
                block_indices: vec![0],
                expected_state_version: None,
            },
        ))
        .unwrap();
    match del_out {
        quire_core::command::CoreOutput::BlocksDeleted {
            deleted,
            structured_warnings,
            ..
        } => {
            assert_eq!(deleted, 1);
            assert!(structured_warnings.iter().any(|w| matches!(
                w.detail,
                Some(quire_core::diagnostics::WarningDetail::PageNumberAnchorRemoved {
                    volume_id: 1,
                    ref chapter_title,
                }) if chapter_title == "Part II"
            )));
        }
        _ => panic!("expected BlocksDeleted"),
    }

    // Deleting blocks on a non-anchored chapter emits no numbering-reset warning.
    let quiet_del = warn_sess
        .execute(CoreCommand::EditText(
            quire_core::command::EditTextCommand::DeleteBlocks {
                node_id: NodeId(1),
                block_indices: vec![0],
                expected_state_version: None,
            },
        ))
        .unwrap();
    match quiet_del {
        quire_core::command::CoreOutput::BlocksDeleted {
            deleted,
            warnings,
            structured_warnings,
        } => {
            assert_eq!(deleted, 1);
            assert!(warnings.is_empty());
            assert!(structured_warnings.is_empty());
        }
        _ => panic!("expected BlocksDeleted"),
    }

    // Ungrouping a content-bearing Part container is rejected while leaving its anchor intact.
    let mut ungroup_sess = common::make_session(part_warn_work, false).unwrap();
    ungroup_sess
        .set_typography(
            1,
            TypographyPatch {
                page_number_start: Some(PageNumberStart::Chapter { node_id: NodeId(2) }),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(matches!(
        ungroup_sess.execute(CoreCommand::OrganizeLiterary(
            quire_core::command::OrganizeLiteraryCommand::Ungroup { node_id: NodeId(2) },
        )),
        Err(SessionError::InvalidInput(_))
    ));
    assert_eq!(
        ungroup_sess.project().unwrap().volumes[0]
            .layout
            .page_number_start,
        PageNumberStart::Chapter { node_id: NodeId(2) }
    );

    // Large books (>200 chapters) expose every printable chapter in `page_number_chapters` on
    // VolumeSettingsView even when `inspect_structure` returns a paginated outline window.
    let large_sess = common::make_session(make_flat_work(250, 10), false).unwrap();
    let paged_struct = large_sess.inspect_structure(0, 50).unwrap();
    assert!(paged_struct.tree_truncated);
    let large_view = large_sess.get_volume_settings(1).unwrap();
    assert_eq!(large_view.page_number_chapters.len(), 250);
    assert_eq!(large_view.page_number_chapters[239].id, NodeId(240));
    assert!(
        large_view.bounds.edit.max_word_filter_chars == quire_core::policy::MAX_WORD_FILTER_CHARS
    );

    // Bulk block deletion runs linearly for large chapters and preserves exact surviving order.
    let mut bulk_work = make_flat_work(1, 5);
    bulk_work.tree = vec![LiteraryNode {
        id: NodeId(1),
        title: "Long".into(),
        kind: NodeKind::Chapter,
        blocks: (0..10_000)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Block {i}"))]))
            .collect(),
        children: Vec::new(),
    }];
    let mut bulk_sess = common::make_session(bulk_work, false).unwrap();
    let even_indices: Vec<usize> = (0..10_000).step_by(2).collect();
    assert_eq!(
        bulk_sess.delete_blocks(NodeId(1), &even_indices).unwrap(),
        5_000
    );
    let remaining_blocks = &bulk_sess.project().unwrap().work().unwrap().tree[0].blocks;
    assert_eq!(remaining_blocks.len(), 5_000);
    assert_eq!(remaining_blocks[0].plain_text(), "Block 1");
    assert_eq!(remaining_blocks[4_999].plain_text(), "Block 9999");

    // Word filter bounds match identically across list_accepted_words and review_words.
    let exact_max = "漢".repeat(quire_core::policy::MAX_WORD_FILTER_CHARS);
    let over_max = "漢".repeat(quire_core::policy::MAX_WORD_FILTER_CHARS + 1);
    assert!(
        bulk_sess
            .list_accepted_words_filtered(Some(&exact_max))
            .is_ok()
    );
    assert!(matches!(
        bulk_sess.list_accepted_words_filtered(Some(&over_max)),
        Err(SessionError::InvalidInput(_))
    ));
    let review_opts = quire_core::spell::WordReviewOptions {
        filter: Some(over_max),
        ..Default::default()
    };
    assert!(matches!(
        bulk_sess.review_words(&review_opts),
        Err(SessionError::InvalidInput(_))
    ));
}
