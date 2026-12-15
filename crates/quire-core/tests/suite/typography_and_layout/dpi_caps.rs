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
