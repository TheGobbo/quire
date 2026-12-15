use crate::common;
use quire_core::images::{AssetBatchPayload, DpiSeverity, StagedBatchFileInput, inspect_image};
use quire_core::model::{
    Asset, AssetId, Block, ImagePlacement, ImageSpec, ImageSpecPatch, Inline, LayoutSpec,
    LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
};
use quire_core::typeset::PreviewFormat;

fn repeated_figure(id: &AssetId, caption_first: bool, nested: bool) -> Work {
    let figure = |captioned: bool| Block::Image {
        asset_id: id.clone(),
        alt: "Map".into(),
        caption: captioned.then(|| "Plate one.".into()),
    };
    let last = figure(!caption_first);
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Two maps".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Atlas".into(),
            blocks: vec![
                figure(caption_first),
                Block::paragraph(vec![Inline::Text("Across the river.".into())]),
                if nested {
                    Block::BlockQuote(vec![Block::BlockQuote(vec![last])])
                } else {
                    last
                },
            ],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    work.assets
        .insert(id.0.clone(), "image/png", common::make_png(400, 1100));
    work
}

#[test]
fn worst_printed_resolution_selects_its_own_page_even_inside_quotes() {
    let id = AssetId("map.png".into());
    for (caption_first, nested) in [(true, false), (false, false), (true, true)] {
        let Some(mut session) =
            common::make_session(repeated_figure(&id, caption_first, nested), true)
        else {
            return;
        };
        for placement in [
            ImagePlacement::Inline,
            ImagePlacement::FullPagePlate,
            ImagePlacement::Hidden,
        ] {
            session
                .configure_image(
                    id.clone(),
                    ImageSpecPatch {
                        placement: Some(placement),
                        ..Default::default()
                    },
                )
                .unwrap();
            let before = session.inspect_images(1).unwrap().remove(0);
            assert!(
                before.page.is_none(),
                "previous layout's page leaked into the draft"
            );
            let compiled = session.compile_and_inspect(1).unwrap();
            let preview = session
                .preview_chapter(1, Some(NodeId(1)), 1, PreviewFormat::Svg)
                .unwrap();
            let after = session.inspect_images(1).unwrap().remove(0);
            assert_eq!(before.occurrences, after.occurrences);
            if placement == ImagePlacement::Hidden {
                assert!(preview.image_pages.is_empty());
                assert!(compiled.image_pages.is_empty() && compiled.image_warnings.is_empty());
                assert!(after.page.is_none() && after.effective_dpi.is_none());
                continue;
            }
            let [first, second] = after.occurrences.as_slice() else {
                panic!("expected both maps")
            };
            let (worst, better) = if caption_first {
                (second, first)
            } else {
                (first, second)
            };
            assert!(worst.effective_dpi.unwrap() < better.effective_dpi.unwrap());
            assert_eq!(compiled.image_pages.len(), 2);
            assert_eq!(
                compiled.image_pages.keys().collect::<Vec<_>>(),
                preview.image_pages.keys().collect::<Vec<_>>()
            );
            assert!(
                preview.image_pages[&first.occurrence_key]
                    < preview.image_pages[&second.occurrence_key]
            );
            assert!(
                compiled.image_pages[&first.occurrence_key]
                    < compiled.image_pages[&second.occurrence_key]
            );
            assert_eq!(
                after.occurrence_key.as_deref(),
                Some(worst.occurrence_key.as_str())
            );
            assert_eq!(after.effective_dpi, worst.effective_dpi);
            assert_eq!(
                after.page,
                Some(compiled.image_pages[&worst.occurrence_key])
            );
            assert_eq!(compiled.image_warnings.len(), 1);
            let warning = &compiled.image_warnings[0];
            assert_eq!(
                (warning.page, warning.effective_dpi),
                (after.page, after.effective_dpi)
            );
            if placement == ImagePlacement::Inline {
                assert_eq!(better.severity, Some(DpiSeverity::Ok));
                assert_eq!(worst.severity, Some(DpiSeverity::Low));
                assert!(worst.limits.is_none() && better.limits.is_some());
            }

            let staged = session
                .stage_book_asset_batch(
                    AssetBatchPayload::Files(vec![StagedBatchFileInput {
                        filename: id.0.clone(),
                        bytes: common::make_png(800, 2200),
                        mime: Some("image/png".into()),
                        declared_size_bytes: None,
                    }]),
                    Some(1),
                )
                .unwrap();
            let row = &staged.rows[0];
            assert_eq!(row.dpi_before, after.effective_dpi);
            assert!((row.dpi_after.unwrap() - 2.0 * after.effective_dpi.unwrap()).abs() < 0.2);
        }
    }
}

#[test]
fn unreadable_sources_remain_identifiable_without_warning_about_hidden_prints() {
    let id = AssetId("broken".into());
    for mime in ["image/svg+xml", "image/png"] {
        let asset = Asset::new(mime, b"not an image".to_vec());
        for placement in [
            ImagePlacement::Inline,
            ImagePlacement::FullPagePlate,
            ImagePlacement::Hidden,
        ] {
            let spec = ImageSpec {
                placement,
                ..Default::default()
            };
            let diag = inspect_image(&id, &asset, &spec, &LayoutSpec::default());
            assert!(diag.unreadable && diag.effective_dpi.is_none());
            assert_eq!(
                diag.severity == DpiSeverity::Ok,
                placement == ImagePlacement::Hidden
            );
        }
    }
}

#[test]
fn threshold_notes_preserve_the_decimal_used_for_classification() {
    let asset = Asset::new("image/png", common::make_png(776, 500));
    let spec = ImageSpec {
        cap_to_natural_size: false,
        ..Default::default()
    };
    let diag = inspect_image(
        &AssetId("map.png".into()),
        &asset,
        &spec,
        &LayoutSpec::default(),
    );
    assert_eq!(diag.effective_dpi, Some(199.9));
    assert!(diag.note.unwrap().contains("199.9 DPI < 200"));
}
