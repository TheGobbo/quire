use quire_core::model::{
    AssetId, AssetStore, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
};

use crate::common;

#[test]
fn replace_book_asset_updates_dpi_invalidates_cache_and_roundtrips_undo_redo() {
    use quire_core::command::{CoreCommand, CoreOutput, ReplaceBookAssetCommand};
    use quire_core::error::{ErrorReason, SessionError};
    use quire_core::images::DpiSeverity;

    let low_res_png = common::make_png(40, 30);
    let high_res_png = common::make_png(1200, 800);
    let other_png = common::make_png(400, 300);
    let svg_bytes =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='200' height='120'><rect width='200' height='120'/></svg>"
            .to_vec();

    let fig1 = AssetId("OEBPS/images/fig-1.jpg".into());
    let fig2 = AssetId("OEBPS/images/fig-2.png".into());

    let mut assets = AssetStore::default();
    assets.insert(fig1.0.clone(), "image/png", low_res_png.clone());
    assets.insert(fig2.0.clone(), "image/png", other_png.clone());

    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Edition".into(),
            authors: vec!["Author".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Opening paragraph.".into())]),
                    Block::Image {
                        asset_id: fig1.clone(),
                        alt: "Figure 1".into(),
                        caption: None,
                    },
                    // Duplicate reference in same chapter must be deduplicated in used_in_node_ids.
                    Block::Image {
                        asset_id: fig1.clone(),
                        alt: "Figure 1 again".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![Block::Image {
                    asset_id: fig2.clone(),
                    alt: String::new(),
                    caption: None,
                }],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(3),
                kind: NodeKind::Chapter,
                title: "Chapter 3".into(),
                blocks: vec![Block::BlockQuote(vec![Block::Image {
                    asset_id: fig1.clone(),
                    alt: String::new(),
                    caption: None,
                }])],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };

    let before_imgs = session.inspect_images(1).unwrap();
    let before_fig1 = before_imgs.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(before_fig1.node_id, None);
    assert_eq!(before_fig1.used_in_node_ids, vec![NodeId(1), NodeId(3)]);
    assert_eq!(before_fig1.width_px, Some(40));
    assert_eq!(before_fig1.height_px, Some(30));
    assert_eq!(before_fig1.severity, DpiSeverity::Critical);
    let before_fig2 = before_imgs.iter().find(|d| d.asset_id == fig2).unwrap();
    assert_eq!(before_fig2.used_in_node_ids, vec![NodeId(2)]);

    // Populate compile cache, then verify replacement invalidates it.
    session.compile_and_inspect(1).unwrap();
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_some()
    );

    // Replace with high-res PNG and empty mime hint: canonical MIME must sniff as image/png.
    let replaced = match session
        .execute(CoreCommand::ReplaceBookAsset(ReplaceBookAssetCommand {
            asset_id: fig1.clone(),
            mime: String::new(),
            bytes: high_res_png.clone(),
            volume_id: None,
        }))
        .unwrap()
    {
        CoreOutput::BookAssetReplaced(diag) => diag,
        _ => panic!("expected CoreOutput::BookAssetReplaced"),
    };
    assert_eq!(replaced.mime, "image/png");
    assert_eq!(replaced.width_px, Some(1200));
    assert_eq!(replaced.height_px, Some(800));
    assert_eq!(replaced.severity, DpiSeverity::Ok);
    assert!(replaced.effective_dpi.unwrap() >= 200.0);
    assert_eq!(replaced.used_in_node_ids, vec![NodeId(1), NodeId(3)]);
    assert!(
        session
            .get_volume_settings(1)
            .unwrap()
            .compiled_signature_plan
            .is_none(),
        "replacing a book asset must invalidate compiled cache"
    );
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", high_res_png.as_slice()))
    );
    assert_eq!(
        session.get_asset(&fig2),
        Some(("image/png", other_png.as_slice()))
    );

    // Undo restores exact original bytes and DPI; Redo restores exact replacement.
    let undo_rep = session.undo().unwrap();
    assert_eq!(undo_rep.reverted_action, "replace_book_asset");
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", low_res_png.as_slice()))
    );
    let after_undo = session.inspect_images(1).unwrap();
    let undone_fig1 = after_undo.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(undone_fig1.width_px, Some(40));
    assert_eq!(undone_fig1.severity, DpiSeverity::Critical);

    let redo_rep = session.redo().unwrap();
    assert_eq!(redo_rep.reapplied_action, "replace_book_asset");
    assert_eq!(
        session.get_asset(&fig1),
        Some(("image/png", high_res_png.as_slice()))
    );
    let after_redo = session.inspect_images(1).unwrap();
    let redone_fig1 = after_redo.iter().find(|d| d.asset_id == fig1).unwrap();
    assert_eq!(redone_fig1.width_px, Some(1200));
    assert_eq!(redone_fig1.severity, DpiSeverity::Ok);

    // SVG replacement sets canonical image/svg+xml and Ok severity with None DPI.
    let svg_diag = session
        .replace_book_asset(&fig1, "", svg_bytes.clone())
        .unwrap();
    assert_eq!(svg_diag.mime, "image/svg+xml");
    assert_eq!(svg_diag.severity, DpiSeverity::Ok);
    assert_eq!(svg_diag.effective_dpi, None);

    // Validation, sniffing, and missing-asset errors.
    // A valid PNG with a misleading `image/svg+xml` hint still sniffs cleanly as PNG.
    let misnamed_png = session
        .replace_book_asset(&fig1, "image/svg+xml", high_res_png.clone())
        .unwrap();
    assert_eq!(misnamed_png.mime, "image/png");
    // Truncated SVG without closing tag is rejected before compile, even without a MIME hint,
    // and reports an SVG error rather than a raster decode failure.
    let truncated_err = session
        .replace_book_asset(
            &fig1,
            "",
            b"<svg xmlns='http://www.w3.org/2000/svg'><rect".to_vec(),
        )
        .unwrap_err()
        .to_string();
    assert!(
        truncated_err.contains("SVG"),
        "expected SVG error, got: {truncated_err}"
    );
    // Compile-breaking SVGs (0x0, negative size, undeclared XML entity, external linked hrefs)
    // must be refused upfront so they cannot poison `compile_book`.
    for (label, bad_svg) in [
        ("zero size", &b"<svg xmlns='http://www.w3.org/2000/svg' width='0' height='0'/>"[..]),
        (
            "negative size",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='-10' height='20'/>"[..],
        ),
        (
            "undeclared entity",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><text>&xxe;</text></svg>"[..],
        ),
        (
            "file href",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><image href='file:///etc/passwd' width='10' height='10'/></svg>"[..],
        ),
        (
            "http href",
            &b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'><image href='https://example.com/a.png' width='10' height='10'/></svg>"[..],
        ),
        (
            "non-svg xml",
            &b"<html><body>not an svg</body></html>"[..],
        ),
    ] {
        let err = session
            .replace_book_asset(&fig1, "image/svg+xml", bad_svg.to_vec())
            .expect_err(&format!("{label} SVG must be rejected upfront"));
        assert!(
            matches!(
                err,
                SessionError::Rejected {
                    reason: ErrorReason::InvalidImage,
                    ..
                }
            ),
            "{label}: expected an invalid-image rejection, got {err:?}"
        );
        assert!(
            err.to_string().contains("SVG"),
            "{label}: expected SVG diagnostic, got {err}"
        );
    }
    assert!(matches!(
        session.replace_book_asset(&AssetId("missing.png".into()), "image/png", high_res_png),
        Err(SessionError::AssetNotFound(_))
    ));
    assert!(matches!(
        session.replace_book_asset(&fig1, "image/png", b"not-a-valid-image".to_vec()),
        Err(SessionError::Rejected {
            reason: ErrorReason::InvalidImage,
            ..
        })
    ));
    assert!(matches!(
        session.replace_book_asset(&fig1, "image/png", Vec::new()),
        Err(SessionError::Rejected {
            reason: ErrorReason::EmptyFile,
            ..
        })
    ));
}

#[test]
fn export_book_assets_zip_sanitizes_resolves_collisions_and_rejects_empty_books() {
    use quire_core::command::{CoreCommand, CoreOutput};
    use quire_core::error::{ErrorReason, SessionError};
    use std::collections::BTreeSet;
    use std::io::{Cursor, Read};

    let png_a = common::make_png(40, 30);
    let png_b = common::make_png(50, 40);
    let png_c = common::make_png(60, 50);
    let svg_extra =
        b"<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'></svg>".to_vec();

    let id_traversal = AssetId("../evil/../../fig-1.jpg".into());
    let id_collide_1 = AssetId("OEBPS/ch2/fig-1.png".into());
    let id_collide_case = AssetId("OEBPS/ch3/FIG-1.PNG".into());
    let id_unreferenced = AssetId("extras/ornament.svg".into());
    let id_win_reserved = AssetId("OEBPS/con.png".into());

    let mut assets = AssetStore::default();
    assets.insert(id_traversal.0.clone(), "image/png", png_a.clone());
    assets.insert(id_collide_1.0.clone(), "image/png", png_b.clone());
    assets.insert(id_collide_case.0.clone(), "image/png", png_c.clone());
    assets.insert(
        id_unreferenced.0.clone(),
        "image/svg+xml",
        svg_extra.clone(),
    );
    assets.insert(id_win_reserved.0.clone(), "image/png", png_a.clone());

    let work = Work {
        metadata: WorkMetadata {
            title: "ZIP Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: id_traversal,
                    alt: String::new(),
                    caption: None,
                },
                Block::Image {
                    asset_id: id_collide_1,
                    alt: String::new(),
                    caption: None,
                },
                Block::Image {
                    asset_id: id_collide_case,
                    alt: String::new(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, false) else {
        return;
    };
    let (zip_bytes, asset_count) = match session.execute(CoreCommand::ExportBookAssetsZip).unwrap()
    {
        CoreOutput::BookAssetsZip {
            zip_bytes,
            asset_count,
        } => (zip_bytes, asset_count),
        _ => panic!("expected CoreOutput::BookAssetsZip"),
    };
    assert_eq!(asset_count, 5);

    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).expect("valid zip");
    assert_eq!(archive.len(), 5);
    let mut lower_names = BTreeSet::new();
    let mut payloads = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        assert_eq!(entry.compression(), zip::CompressionMethod::Stored);
        assert!(!name.starts_with('/'), "must be relative: {name}");
        assert!(!name.contains(".."), "must not traverse: {name}");
        assert!(
            !name.contains('/') && !name.contains('\\'),
            "basename only: {name}"
        );
        assert!(
            lower_names.insert(name.to_ascii_lowercase()),
            "case-insensitive collision: {name}"
        );
        let mut buf = Vec::new();
        entry.read_to_end(&mut buf).unwrap();
        payloads.push((name, buf));
    }
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "fig-1.png" && *b == png_a)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "fig-1_2.png" && *b == png_b)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "FIG-1_3.png" && *b == png_c)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "ornament.svg" && *b == svg_extra)
    );
    assert!(
        payloads
            .iter()
            .any(|(n, b)| n == "con_img.png" && *b == png_a)
    );

    for (id, asset) in &session.project().unwrap().work().unwrap().assets.items {
        let name = session.book_asset_export_name(id).unwrap();
        assert!(
            payloads
                .iter()
                .any(|(n, b)| *n == name && *b == asset.bytes)
        );
    }
    assert!(
        session
            .book_asset_export_name(&AssetId("missing".into()))
            .is_none()
    );

    // Book with zero illustrations rejects export cleanly.
    let empty_work = Work {
        metadata: WorkMetadata {
            title: "Text Only".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("No pictures.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };
    let Some(empty_session) = common::make_session(empty_work, false) else {
        return;
    };
    let err = empty_session.export_book_assets_zip().unwrap_err();
    assert!(
        matches!(
            err,
            SessionError::Rejected {
                reason: ErrorReason::NoIllustrations,
                ..
            }
        ),
        "expected empty-illustrations rejection, got: {err:?}"
    );
}

#[test]
fn bulk_zip_names_match_sequential_allocation_even_when_real_stems_claim_suffixes() {
    use quire_core::images::{compute_book_asset_export_names, safe_zip_asset_filename};
    use std::collections::HashSet;
    let png = common::make_png(2, 2);
    let mut work = Work::default();
    for i in 0..240 {
        let stem = match i % 5 {
            0 => format!("Plate_{}", i / 5 + 2),
            1 => "PLATE".into(),
            2 => "plate".into(),
            3 => "Plate_3".into(),
            _ => "Plate_3_2".into(),
        };
        work.assets.insert(
            format!("chapters/{i:03}/{stem}.png"),
            "image/png",
            png.clone(),
        );
    }
    let mut used = HashSet::new();
    for (id, name) in compute_book_asset_export_names(&work) {
        let mime = &work.assets.get(&id).unwrap().mime;
        assert_eq!(name, safe_zip_asset_filename(&id.0, mime, &mut used));
    }
}

#[test]
fn batch_review_tracks_possible_name_owners_across_format_changes_and_reading_order() {
    use quire_core::images::{AssetBatchPayload, AssetBatchRowStatus, StagedBatchFileInput};
    let shared = [
        "north/Map.png",
        "south/map.png",
        "MAP_2.png",
        "map_2_2.png",
        "map_3.png",
        "sea+wall.png",
        "sea.wall.png",
        "côte.jpg",
        "c_te.png",
    ];
    let independent = ["map_5.png", "sea-wall.png", "lone.png", "lone_2.png"];
    let old = common::make_png(40, 30);
    let edited = common::make_png(90, 80);
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    for reverse in [false, true] {
        let mut assets = AssetStore::default();
        let mut blocks = Vec::new();
        for name in shared.into_iter().chain(independent) {
            assets.insert(name, "image/png", old.clone());
            blocks.push(Block::Image {
                asset_id: AssetId(name.into()),
                alt: String::new(),
                caption: None,
            });
        }
        if reverse {
            blocks.reverse();
        }
        let work = Work {
            assets,
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Maps".into(),
                blocks,
                children: vec![],
            }],
            ..Default::default()
        };
        let Some(mut session) = common::make_session(work, false) else {
            return;
        };
        let original = session.inspect_images(1).unwrap();
        for convert in [false, true] {
            if convert {
                session
                    .replace_book_asset(&AssetId(shared[0].into()), "image/svg+xml", svg.to_vec())
                    .unwrap();
            }
            let current = session.inspect_images(1).unwrap();
            for changed in [false, true] {
                let input = current
                    .iter()
                    .map(|image| StagedBatchFileInput {
                        filename: image.export_name.clone().unwrap(),
                        mime: None,
                        bytes: if changed {
                            edited.clone()
                        } else {
                            session.get_asset(&image.asset_id).unwrap().1.to_vec()
                        },
                        declared_size_bytes: None,
                    })
                    .collect();
                let report = session
                    .stage_book_asset_batch(AssetBatchPayload::Files(input), Some(1))
                    .unwrap();
                assert_eq!(report.rows.len(), current.len());
                for row in report.rows {
                    let id = row.matched_asset_id.unwrap();
                    assert_eq!(
                        row.status,
                        if changed {
                            AssetBatchRowStatus::Matched
                        } else {
                            AssetBatchRowStatus::Unchanged
                        }
                    );
                    assert_eq!(
                        row.review_target,
                        changed && shared.contains(&id.0.as_str()),
                        "{}",
                        id.0
                    );
                }
            }
        }
        for image in original {
            let returned = StagedBatchFileInput {
                filename: image.export_name.unwrap(),
                mime: None,
                bytes: edited.clone(),
                declared_size_bytes: None,
            };
            let report = session
                .stage_book_asset_batch(AssetBatchPayload::Files(vec![returned]), Some(1))
                .unwrap();
            let row = &report.rows[0];
            if row.status == AssetBatchRowStatus::Matched
                && row.matched_asset_id.as_ref() != Some(&image.asset_id)
            {
                assert!(row.review_target, "{row:?}");
            }
        }
    }
}
