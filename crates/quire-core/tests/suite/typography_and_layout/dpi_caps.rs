use crate::common;
use quire_core::error::SessionError;
use quire_core::model::{
    AssetId, Block, ImagePlacement, ImageSpecPatch, LiteraryNode, NodeId, NodeKind, Work,
    WorkMetadata,
};
use quire_core::session::QuireSession;
use quire_core::structure::PhysicalSplitSpec;

fn image(name: &str) -> Block {
    Block::Image {
        asset_id: AssetId(name.into()),
        alt: name.into(),
        caption: Some("Source caption".into()),
    }
}

fn book_pair(with_font: bool) -> Option<QuireSession> {
    let chapter = |id, blocks| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: format!("Chapter {id}"),
        blocks,
        children: vec![],
    };
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Two books".into(),
            ..Default::default()
        },
        tree: vec![
            chapter(
                1,
                vec![
                    image("shared"),
                    image("plate"),
                    image("hidden"),
                    image("svg"),
                ],
            ),
            chapter(
                2,
                vec![
                    Block::BlockQuote(vec![image("nested"), image("shared")]),
                    image("local"),
                ],
            ),
            chapter(3, vec![image("excluded")]),
        ],
        ..Default::default()
    };
    for name in [
        "shared", "local", "nested", "plate", "hidden", "excluded", "unused", "cover",
    ] {
        work.assets
            .insert(name, "image/png", common::make_png(96, 60));
    }
    work.assets.cover = Some(AssetId("cover".into()));
    work.assets.insert("svg", "image/svg+xml", br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><rect width="100" height="100"/></svg>"#.to_vec());
    let mut session = common::make_session(work, with_font)?;
    session
        .update_node(NodeId(3), None, None, Some(true))
        .unwrap();
    session
        .set_physical_splits(
            (1..=2)
                .map(|id| PhysicalSplitSpec {
                    title: format!("Book {id}"),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(id)],
                    include_toc: None,
                    toc: None,
                })
                .collect(),
        )
        .unwrap();
    for (name, placement) in [
        ("plate", ImagePlacement::FullPagePlate),
        ("hidden", ImagePlacement::Hidden),
        ("shared", ImagePlacement::Inline),
    ] {
        session
            .configure_image(
                AssetId(name.into()),
                ImageSpecPatch {
                    placement: Some(placement),
                    grayscale: Some(true),
                    width_percent: Some(75.0),
                    caption_override: Some(Some("Keep me".into())),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    session
        .configure_image(
            AssetId("local".into()),
            ImageSpecPatch {
                cap_to_natural_size: Some(false),
                ..Default::default()
            },
        )
        .unwrap();
    Some(session)
}

#[test]
fn dpi_caps_count_each_printed_raster_once_and_undo_the_whole_edit() {
    let mut session = book_pair(false).unwrap();
    for volume in 1..=2 {
        let eligible: Vec<_> = session
            .inspect_images(volume)
            .unwrap()
            .into_iter()
            .filter(|img| img.dpi_cap_eligible)
            .map(|img| img.asset_id.0)
            .collect();
        assert_eq!(eligible, ["local", "nested", "shared"]);
    }
    let before = session.project().unwrap().image_overrides.clone();
    let version = session.state_version();
    let depth = session.inspect_structure(0, 10).unwrap().undo_depth;
    let report = session.set_image_dpi_caps(false).unwrap();
    assert_eq!((report.changed, report.eligible), (2, 3));
    assert_eq!(session.state_version(), version + 1);
    let mut expected = before.clone();
    for name in ["nested", "shared"] {
        expected
            .entry(AssetId(name.into()))
            .or_default()
            .cap_to_natural_size = false;
    }
    assert_eq!(session.project().unwrap().image_overrides, expected);
    let noop = session.set_image_dpi_caps(false).unwrap();
    assert_eq!((noop.changed, noop.eligible), (0, 3));
    assert_eq!(session.state_version(), version + 1);
    assert_eq!(
        session.inspect_structure(0, 10).unwrap().undo_depth,
        depth + 1
    );
    let undo = session.undo().unwrap();
    assert_eq!(undo.reverted_action, "set_image_dpi_caps");
    assert_eq!(session.project().unwrap().image_overrides, before);
    session.redo().unwrap();
    assert_eq!(session.project().unwrap().image_overrides, expected);
    let archive = session.export_project_archive().unwrap();
    session.load_project_archive(&archive).unwrap();
    assert_eq!(session.project().unwrap().image_overrides, expected);
    let on = session.set_image_dpi_caps(true).unwrap();
    assert_eq!((on.changed, on.eligible), (3, 3));
    for name in ["local", "nested", "shared"] {
        expected
            .get_mut(&AssetId(name.into()))
            .unwrap()
            .cap_to_natural_size = true;
    }
    assert_eq!(session.project().unwrap().image_overrides, expected);
}

#[test]
fn dpi_caps_only_clear_compiled_books_for_real_edits_and_reject_pdf_source() {
    let Some(mut session) = book_pair(true) else {
        return;
    };
    session.set_image_dpi_caps(true).unwrap();
    for volume in 1..=2 {
        session.compile_and_inspect(volume).unwrap();
    }
    assert_eq!(session.set_image_dpi_caps(true).unwrap().changed, 0);
    assert!(session.compiled_pdf(2).is_some());
    let pdf = session.compiled_pdf(1).unwrap().to_vec();
    assert_eq!(session.set_image_dpi_caps(false).unwrap().changed, 3);
    for volume in 1..=2 {
        assert!(session.compiled_pdf(volume).is_none());
    }
    session.import_pdf(None, pdf).unwrap();
    assert!(matches!(
        session.set_image_dpi_caps(true),
        Err(SessionError::UnsupportedForPdf("set_image_dpi_caps"))
    ));
}

#[test]
fn replacement_review_tracks_the_lowest_printed_dpi_across_books() {
    use quire_core::images::{
        AssetBatchPayload, StagedBatchFileInput, compute_book_asset_export_names,
    };
    use quire_core::model::{ImageRotation, PageArtworkFit, PageArtworkFramingPatch};
    use quire_core::session::TypographyPatch;
    use std::collections::BTreeMap;

    let id = |name: &str| AssetId(name.to_owned());
    for narrow in [1, 2] {
        let wide = 3 - narrow;
        let mut session = book_pair(false).unwrap();
        session.set_image_dpi_caps(false).unwrap();
        session
            .set_typography(
                narrow,
                TypographyPatch {
                    trim_width_mm: Some(108.0),
                    trim_height_mm: Some(248.0),
                    include_title_page: Some(false),
                    title_page_asset: Some(Some(id("excluded"))),
                    include_end_page: Some(true),
                    end_page_asset: Some(Some(id("local"))),
                    end_page_framing: Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        rotation: Some(ImageRotation::Deg90),
                        zoom: Some(1.3),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        session
            .set_typography(
                wide,
                TypographyPatch {
                    trim_width_mm: Some(182.0),
                    trim_height_mm: Some(162.0),
                    include_title_page: Some(true),
                    title_page_asset: Some(Some(id("hidden"))),
                    include_end_page: Some(false),
                    end_page_asset: Some(Some(id("unused"))),
                    ..Default::default()
                },
            )
            .unwrap();
        session
            .configure_image(
                id("shared"),
                ImageSpecPatch {
                    occurrence_caption_overrides: Some(Some(BTreeMap::from([(
                        "2:0.1".into(),
                        Some(String::new()),
                    )]))),
                    ..Default::default()
                },
            )
            .unwrap();

        // Use each book's own figure and book-page diagnostics as an independent oracle.
        let printed = |s: &QuireSession| {
            let mut lowest = BTreeMap::new();
            for book in [1, 2] {
                let figures = s.inspect_images(book).unwrap().into_iter().filter(|d| {
                    d.occurrence_key.is_some() && d.placement != ImagePlacement::Hidden
                });
                let pages = s.get_volume_settings(book).unwrap().artwork_diagnostics;
                for d in figures.chain(pages) {
                    let entry =
                        lowest
                            .entry(d.asset_id)
                            .or_insert((d.effective_dpi, d.severity, book));
                    if d.effective_dpi < entry.0 {
                        *entry = (d.effective_dpi, d.severity, book);
                    }
                }
            }
            lowest
        };
        let before = printed(&session);
        let work = session.project().unwrap().work().unwrap();
        let files: Vec<_> = compute_book_asset_export_names(work)
            .into_iter()
            .rev()
            .map(|(asset, filename)| StagedBatchFileInput {
                filename,
                bytes: if asset == id("nested") || asset == id("unused") {
                    work.assets.get(&asset).unwrap().bytes.to_vec()
                } else {
                    common::make_png(120, 900)
                },
                mime: None,
                declared_size_bytes: None,
            })
            .collect();
        let reviews: Vec<_> = [None, Some(wide), Some(narrow)]
            .into_iter()
            .map(|volume| {
                let report = session
                    .stage_book_asset_batch(AssetBatchPayload::Files(files.clone()), volume)
                    .unwrap();
                assert_eq!(report.volume_id, volume.unwrap_or(1));
                assert_eq!(report.unchanged_count, 2);
                assert_eq!(report.matched_count + report.unchanged_count, files.len());
                report
            })
            .collect();
        let last = reviews.last().unwrap();
        let applied = session
            .apply_book_asset_batch(&last.batch_id, None, Some(last.state_version))
            .unwrap();
        let after = printed(&session);
        assert_eq!(
            (before[&id("shared")].2, after[&id("shared")].2),
            (wide, narrow)
        );
        assert_eq!(before[&id("hidden")].2, wide);
        assert_eq!(after[&id("local")].2, narrow);
        for name in ["unused", "excluded", "cover"] {
            assert!(!after.contains_key(&id(name)));
        }
        for review in reviews {
            for row in review.rows {
                let asset = row.matched_asset_id.unwrap();
                for (measured, expected) in [
                    ((row.dpi_before, row.severity_before), before.get(&asset)),
                    ((row.dpi_after, row.severity_after), after.get(&asset)),
                ] {
                    assert_eq!(
                        measured,
                        expected.map_or((None, None), |(dpi, severity, _)| (*dpi, Some(*severity))),
                        "{asset:?} from {}",
                        review.volume_id
                    );
                }
            }
        }
        for diag in applied.diagnostics {
            if diag.occurrence_key.is_none() {
                assert!(diag.limits.is_some());
                assert!(diag.effective_dpi.is_none() && diag.effective_width_percent.is_none());
            }
        }
    }
}

#[test]
fn replacement_review_separates_vectors_decode_failures_and_unprinted_slots() {
    use quire_core::images::{AssetBatchPayload, DpiSeverity, StagedBatchFileInput};
    use quire_core::session::TypographyPatch;
    use std::collections::BTreeMap;

    let id = |s: &str| AssetId(s.to_owned());
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Divided part".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Part,
            title: "Part".into(),
            blocks: vec![image("broken")],
            children: vec![LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter".into(),
                blocks: vec![image("drawing"), image("hidden")],
                children: vec![],
            }],
        }],
        ..Default::default()
    };
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="12" height="18"><rect width="12" height="18"/></svg>"#;
    work.assets
        .insert("broken", "image/png", b"unreadable".to_vec());
    work.assets.insert("drawing", "image/svg+xml", svg.to_vec());
    for name in ["first", "continued", "hidden"] {
        work.assets
            .insert(name, "image/png", common::make_png(72, 96));
    }
    let mut session = common::make_session(work, false).unwrap();
    session
        .set_physical_splits(
            (1..=2)
                .map(|v| PhysicalSplitSpec {
                    title: format!("Volume {v}"),
                    subtitle: None,
                    author_line: None,
                    node_ids: vec![NodeId(v)],
                    include_toc: None,
                    toc: None,
                })
                .collect(),
        )
        .unwrap();
    session
        .configure_image(
            id("hidden"),
            ImageSpecPatch {
                placement: Some(ImagePlacement::Hidden),
                ..Default::default()
            },
        )
        .unwrap();
    for (volume, name) in [(1, "first"), (2, "continued")] {
        session
            .set_typography(
                volume,
                TypographyPatch {
                    divider_page_assets: BTreeMap::from([(NodeId(1), Some(id(name)))]),
                    ..Default::default()
                },
            )
            .unwrap();
    }
    let files = [
        "first.svg",
        "continued.svg",
        "broken.png",
        "drawing.png",
        "hidden.png",
    ]
    .map(|filename| StagedBatchFileInput {
        filename: filename.into(),
        bytes: if filename.ends_with(".svg") {
            svg.to_vec()
        } else {
            common::make_png(150, 200)
        },
        mime: None,
        declared_size_bytes: None,
    });
    let report = session
        .stage_book_asset_batch(AssetBatchPayload::Files(files.into()), Some(2))
        .unwrap();
    let row = |name: &str| {
        report
            .rows
            .iter()
            .find(|r| r.matched_asset_id.as_ref() == Some(&id(name)))
            .unwrap()
    };
    for name in ["hidden", "continued"] {
        let r = row(name);
        assert_eq!(
            (
                r.dpi_before,
                r.severity_before,
                r.dpi_after,
                r.severity_after
            ),
            (None, None, None, None)
        );
    }
    // The part opens its own divider before the introduction, then continues without one.
    let first = row("first");
    assert!(first.dpi_before.is_some());
    assert_eq!(
        (first.dpi_after, first.severity_after),
        (None, Some(DpiSeverity::Ok))
    );
    for (name, old) in [
        ("drawing", DpiSeverity::Ok),
        ("broken", DpiSeverity::Critical),
    ] {
        let r = row(name);
        assert_eq!((r.dpi_before, r.severity_before), (None, Some(old)));
        assert!(r.dpi_after.is_some() && r.severity_after.is_some());
    }
}
