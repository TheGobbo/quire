use std::collections::BTreeMap;

use quire_core::images::DpiSeverity;
use quire_core::model::{
    AssetId, AssetStore, Block, DropCapStyle, ImagePlacement, Inline, LiteraryNode, NodeId,
    NodeKind, Work, WorkMetadata,
};
use quire_core::session::TypographyPatch;

use crate::common;

#[test]
fn vector_pages_report_the_typesetter_viewport_and_each_physical_frame() {
    use quire_core::images::{
        inspect_layout_artwork, page_artwork_frame_mm, probe_image_intrinsic_dims,
    };
    use quire_core::model::{
        DEFAULT_PAPER_CALIPER_MM, ImageRotation, LayoutSpec, PageArtworkFit, PageArtworkFraming,
        PhysicalBook,
    };

    let id = AssetId("frontispiece".into());
    let mut book = PhysicalBook {
        id: 1,
        title: "Plates".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: Vec::new(),
        toc: Default::default(),
        imposition: Default::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        layout: LayoutSpec {
            include_title_page: true,
            title_page_asset: Some(id.clone()),
            include_end_page: true,
            end_page_asset: Some(id.clone()),
            end_page_framing: PageArtworkFraming {
                fit: PageArtworkFit::Margins,
                rotation: ImageRotation::Deg90,
                ..Default::default()
            },
            ..Default::default()
        },
    };
    for dimensions in [r#"viewBox="0 0 148 210""#, r#"width="148.4" height="210""#] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" {dimensions}><path d="M0 0h10v10h-10z"/></svg>"#
        );
        let viewport = probe_image_intrinsic_dims("image/svg+xml", svg.as_bytes())
            .unwrap()
            .aspect_dims();
        let mut assets = AssetStore::default();
        assets.insert(&id.0, "image/svg+xml", svg.into_bytes());
        for fit in [PageArtworkFit::Contain, PageArtworkFit::Cover] {
            book.layout.title_page_framing.fit = fit;
            let diagnostics =
                inspect_layout_artwork(&Work::default(), &assets, &book, &[], &Default::default());
            assert_eq!(diagnostics.len(), 2);
            for page in diagnostics {
                let limits = page.limits.expect("vector page geometry");
                assert_eq!(limits.svg_viewport, Some(viewport));
                let frame = page_artwork_frame_mm(&book.layout, page.plate_fit);
                assert_eq!(limits.plate_frame_mm, Some(frame));
                assert!(page.width_px.is_none() && page.height_px.is_none());
                assert!(page.effective_dpi.is_none() && limits.visible_px.is_none());
                assert!(limits.dpi_marks.is_empty());
                assert!(limits.min_width_mm > 0.0);
            }
        }
    }
}

#[test]
fn unprinted_page_vectors_keep_their_viewport_without_print_diagnostics() {
    use quire_core::images::probe_image_intrinsic_dims;
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "First".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("First page.".into())])],
            children: vec![],
        }],
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();
    let mime = "image/svg+xml";
    let raster = session
        .add_custom_asset("photo", "image/png", common::make_png(20, 30))
        .unwrap();
    for size in [r#"viewBox="0 0 148 210""#, r#"width="148.4" height="210""#] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" {size}><path d="M0 0h10v10z"/></svg>"#
        );
        let viewport = probe_image_intrinsic_dims(mime, svg.as_bytes())
            .unwrap()
            .aspect_dims();
        let vector = session
            .add_custom_asset("plate", mime, svg.into_bytes())
            .unwrap();
        for (title, end) in [(false, false), (true, false), (false, true), (false, false)] {
            let view = session
                .set_typography(
                    1,
                    TypographyPatch {
                        include_title_page: Some(title),
                        title_page_asset: Some(Some(vector.clone())),
                        include_end_page: Some(end),
                        end_page_asset: Some(Some(vector.clone())),
                        ..Default::default()
                    },
                )
                .unwrap();
            assert_eq!(
                view.artwork_diagnostics.len(),
                usize::from(title) + usize::from(end)
            );
            let wire = serde_json::to_value(&view).unwrap();
            if title || end {
                assert_eq!(
                    view.artwork_diagnostics[0]
                        .limits
                        .as_ref()
                        .unwrap()
                        .svg_viewport,
                    Some(viewport)
                );
                assert!(wire.get("unprinted_page_svg_viewports").is_none());
            } else {
                assert_eq!(
                    wire["unprinted_page_svg_viewports"],
                    serde_json::json!({"plate": viewport})
                );
            }
        }
    }
    let view = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_asset: Some(Some(raster)),
                end_page_asset: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(view.artwork_diagnostics.is_empty());
    assert!(
        serde_json::to_value(view)
            .unwrap()
            .get("unprinted_page_svg_viewports")
            .is_none()
    );
}

#[test]
fn layout_artwork_dpi_warnings_cover_every_role_before_and_after_compile() {
    use quire_core::images::ImageRole;
    use quire_core::model::PageOrnamentPatch;
    use quire_core::session::ChapterOverridePatch;
    use quire_core::structure::PhysicalSplitSpec;

    let chapter = |id: u32, title: &str| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Chapter,
        title: title.into(),
        blocks: vec![
            Block::paragraph(vec![Inline::Text(
                "The binder trimmed the folded sheets and sewed each signature by hand. ".repeat(6),
            )]),
            Block::SceneBreak,
            Block::paragraph(vec![Inline::Text(
                "Afterwards the boards were glued and pressed overnight. ".repeat(4),
            )]),
        ],
        children: Vec::new(),
    };
    let part = |id: u32, title: &str, children: Vec<LiteraryNode>| LiteraryNode {
        id: NodeId(id),
        kind: NodeKind::Part,
        title: title.into(),
        blocks: Vec::new(),
        children,
    };
    let work = Work {
        metadata: WorkMetadata {
            title: "Artwork".into(),
            authors: vec!["Quire".into()],
            ..Default::default()
        },
        tree: vec![
            part(10, "Part A", vec![chapter(1, "One"), chapter(2, "Two")]),
            part(20, "Part B", vec![chapter(3, "Three"), chapter(4, "Four")]),
        ],
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let split = |title: &str, ids: &[u32]| PhysicalSplitSpec {
        title: title.into(),
        subtitle: None,
        author_line: None,
        node_ids: ids.iter().copied().map(NodeId).collect(),
        include_toc: Some(false),
        toc: None,
    };
    session
        .set_physical_splits(vec![split("Book 1", &[1, 2, 3]), split("Book 2", &[4])])
        .unwrap();

    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"#;
    for (id, mime, bytes) in [
        ("page-lowres", "image/png", common::make_png(96, 96)),
        ("divider-lowres", "image/png", common::make_png(96, 96)),
        ("end-lowres", "image/png", common::make_png(96, 96)),
        ("ch-orn-lowres", "image/png", common::make_png(32, 8)),
        ("div-orn-lowres", "image/png", common::make_png(48, 12)),
        ("orn-lowres", "image/png", common::make_png(40, 10)),
        ("cap-lowres", "image/png", common::make_png(20, 20)),
        ("cap-override", "image/png", common::make_png(16, 16)),
        ("cap-vector", "image/svg+xml", svg.to_vec()),
    ] {
        session.add_custom_asset(id, mime, bytes).unwrap();
    }
    let aid = |s: &str| AssetId(s.into());

    session
        .set_typography(
            1,
            TypographyPatch {
                // A typed A5 trim: the pixel advice below is worked out for it.
                trim_width_mm: Some(148.0),
                trim_height_mm: Some(210.0),
                include_title_page: Some(true),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(true),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(10), Some(aid("divider-lowres")))]),
                chapter_heading_ornament_asset: Some(Some(aid("ch-orn-lowres"))),
                chapter_heading_ornament_height_mm: Some(12.0),
                divider_ornament: Some(PageOrnamentPatch {
                    asset: Some(Some(aid("div-orn-lowres"))),
                    ..Default::default()
                }),
                scene_break_asset: Some(Some(aid("orn-lowres"))),
                drop_cap: Some(DropCapStyle::WoodcutImages {
                    assets_by_letter: BTreeMap::from([
                        ('T', aid("cap-lowres")),
                        ('A', aid("cap-vector")),
                        ('B', aid("cap-lowres")),
                    ]),
                    lines: 3,
                    gap_mm: 2.0,
                }),
                chapter_overrides: BTreeMap::from([(
                    NodeId(2),
                    Some(ChapterOverridePatch {
                        drop_cap_asset: Some(Some(aid("cap-override"))),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap();

    let artwork = session.get_volume_settings(1).unwrap().artwork_diagnostics;
    let find = |role: ImageRole, asset: &str| {
        artwork
            .iter()
            .find(|d| d.role == role && d.asset_id.0 == asset)
            .unwrap_or_else(|| panic!("missing {role:?} {asset}: {artwork:#?}"))
    };
    let title = find(ImageRole::TitlePage, "page-lowres");
    assert_eq!(title.effective_dpi, Some(16.5));
    assert_eq!(title.severity, DpiSeverity::Critical);
    assert_eq!(title.placement, ImagePlacement::FullPagePlate);
    let title_note = title.note.as_deref().unwrap();
    assert!(!title_note.contains("width_percent"));
    assert!(
        title_note.contains("1166x1166 px (200+ DPI recommended)")
            && !title_note.contains("300 DPI"),
        "full-page artwork pixel advice must match 200 DPI: {title_note}"
    );
    let divider = find(ImageRole::DividerPage, "divider-lowres");
    assert_eq!(divider.node_id, Some(NodeId(10)));
    assert_eq!(divider.severity, DpiSeverity::Critical);
    assert_eq!(
        find(ImageRole::EndPage, "end-lowres").severity,
        DpiSeverity::Critical
    );
    for (role, asset) in [
        (ImageRole::ChapterHeadingOrnament, "ch-orn-lowres"),
        (ImageRole::DividerOrnament, "div-orn-lowres"),
        (ImageRole::SceneBreak, "orn-lowres"),
    ] {
        let ornament = find(role, asset);
        assert_eq!(ornament.severity, DpiSeverity::Critical, "{role:?}");
        assert!(
            ornament
                .note
                .as_deref()
                .unwrap()
                .contains("ornament height"),
            "{role:?}"
        );
    }
    let woodcuts: Vec<_> = artwork
        .iter()
        .filter(|d| d.role == ImageRole::DropCap && d.asset_id.0 == "cap-lowres")
        .collect();
    assert_eq!(
        woodcuts.len(),
        1,
        "woodcut assets are listed once per asset"
    );
    assert_eq!(woodcuts[0].node_id, None);
    assert_eq!(woodcuts[0].severity, DpiSeverity::Critical);
    assert!(
        woodcuts[0]
            .note
            .as_deref()
            .unwrap()
            .contains("drop-cap lines")
    );
    let override_cap = find(ImageRole::DropCap, "cap-override");
    assert_eq!(override_cap.node_id, Some(NodeId(2)));
    assert_eq!(override_cap.severity, DpiSeverity::Critical);
    let vector = find(ImageRole::DropCap, "cap-vector");
    assert_eq!(vector.severity, DpiSeverity::Ok);
    assert_eq!(vector.effective_dpi, None);

    // Part B starts in Book 1, so Book 2 prints no divider for it; a disabled title page and
    // end page print no artwork and no ornament either.
    let ornament = Some(PageOrnamentPatch {
        asset: Some(Some(aid("orn-lowres"))),
        ..Default::default()
    });
    session
        .set_typography(
            2,
            TypographyPatch {
                include_title_page: Some(false),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(false),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(20), Some(aid("divider-lowres")))]),
                title_page_ornament: ornament.clone(),
                end_page_ornament: ornament,
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        session
            .get_volume_settings(2)
            .unwrap()
            .artwork_diagnostics
            .is_empty()
    );

    let key = |d: &quire_core::images::ImageDiagnostic| {
        (
            format!("{:?}", d.role),
            d.node_id,
            d.asset_id.0.clone(),
            d.effective_dpi.map(|v| (v * 10.0).round() as i64),
        )
    };
    let mut expected: Vec<_> = artwork
        .iter()
        .filter(|d| d.severity != DpiSeverity::Ok)
        .map(key)
        .collect();
    let compiled = session.compile_and_inspect(1).unwrap();
    let mut actual: Vec<_> = compiled
        .image_warnings
        .iter()
        .filter(|d| d.role != ImageRole::Illustration)
        .map(key)
        .collect();
    expected.sort();
    actual.sort();
    assert_eq!(actual, expected);
    let compiled_2 = session.compile_and_inspect(2).unwrap();
    assert!(compiled_2.image_warnings.is_empty());
}

#[test]
fn page_artwork_framing_compiles_updates_dpi_roundtrips_archive_and_cleans_on_clear() {
    use quire_core::model::{ImageRotation, PageArtworkFit, PageArtworkFramingPatch};
    use quire_core::typeset::PreviewFormat;

    let png_wide = common::make_png(1200, 600);
    let work = Work {
        metadata: WorkMetadata {
            title: "Custom Cover Book".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: Vec::new(),
            children: vec![LiteraryNode {
                id: NodeId(11),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body copy.".into())])],
                children: Vec::new(),
            }],
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("cover-art", "image/png", png_wide));

    // Assign title, divider, and end artwork with Contain default first.
    let view_contain = session
        .set_typography(
            1,
            TypographyPatch {
                include_title_page: Some(true),
                title_page_asset: Some(Some(AssetId("cover-art".into()))),
                divider_page_assets: BTreeMap::from([(
                    NodeId(10),
                    Some(AssetId("cover-art".into())),
                )]),
                include_end_page: Some(true),
                end_page_asset: Some(Some(AssetId("cover-art".into()))),
                ..Default::default()
            },
        )
        .expect("assign artwork");
    let dpi_contain = view_contain
        .artwork_diagnostics
        .iter()
        .find(|d| d.role == quire_core::images::ImageRole::TitlePage)
        .unwrap()
        .effective_dpi
        .unwrap();
    // 1200px across 148mm -> ~205.9 DPI (Ok).
    assert!(
        dpi_contain >= 200.0,
        "expected >=200 DPI, got {dpi_contain}"
    );

    // Switch title to Cover + zoom 1.5, divider to Margins + Deg90, end to Contain + zoom 0.6.
    let view_framed = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_framing: Some(PageArtworkFramingPatch {
                    fit: Some(PageArtworkFit::Cover),
                    zoom: Some(1.5),
                    offset_x: Some(-0.4),
                    offset_y: Some(0.2),
                    ..Default::default()
                }),
                divider_page_framings: BTreeMap::from([(
                    NodeId(10),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Margins),
                        rotation: Some(ImageRotation::Deg90),
                        ..Default::default()
                    }),
                )]),
                end_page_framing: Some(PageArtworkFramingPatch {
                    fit: Some(PageArtworkFit::Contain),
                    zoom: Some(0.6),
                    offset_y: Some(-0.5),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .expect("apply page framing");

    let title_diag = view_framed
        .artwork_diagnostics
        .iter()
        .find(|d| d.role == quire_core::images::ImageRole::TitlePage)
        .unwrap();
    assert_eq!(title_diag.plate_fit, PageArtworkFit::Cover);
    assert!((title_diag.zoom - 1.5).abs() < 1e-6);
    assert!(
        title_diag.effective_dpi.unwrap() < 100.0,
        "zoomed Cover must drop DPI sharply (got {:?})",
        title_diag.effective_dpi
    );
    assert_eq!(title_diag.severity, DpiSeverity::Critical);

    // Compile full book + preview divider page cleanly.
    let compiled = session
        .compile_and_inspect(1)
        .expect("compile framed pages");
    assert_eq!(compiled.special_pages.len(), 3);
    let div_prev = session
        .preview_chapter(1, Some(NodeId(10)), 1, PreviewFormat::Svg)
        .expect("preview framed divider");
    assert_eq!(div_prev.svgs.len(), 1);

    // Archive round-trip preserves all three framings.
    let archive_bytes = session.export_project_archive().expect("export archive");
    let mut reloaded = quire_core::session::QuireSession::new();
    if let Some(fb) = common::load_test_font_bytes() {
        reloaded.add_font_bytes(fb);
    }
    reloaded
        .load_project_archive(&archive_bytes)
        .expect("import archive");
    let reloaded_view = reloaded.get_volume_settings(1).unwrap();
    assert_eq!(
        reloaded_view.layout.title_page_framing.fit,
        PageArtworkFit::Cover
    );
    assert!((reloaded_view.layout.title_page_framing.zoom - 1.5).abs() < 1e-6);
    assert_eq!(
        reloaded_view
            .layout
            .divider_page_framings
            .get(&NodeId(10))
            .unwrap()
            .rotation,
        ImageRotation::Deg90
    );
    assert!((reloaded_view.layout.end_page_framing.offset_y - (-0.5)).abs() < 1e-6);

    // Clearing title_page_asset resets title_page_framing back to default; ungrouping cleans divider_page_framings.
    let cleared = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_asset: Some(None),
                ..Default::default()
            },
        )
        .expect("clear title artwork");
    assert!(cleared.layout.title_page_framing.is_default());

    session
        .ungroup_literary(NodeId(10))
        .expect("ungroup container");
    let after_ungroup = session.get_volume_settings(1).unwrap();
    assert!(
        !after_ungroup
            .layout
            .divider_page_framings
            .contains_key(&NodeId(10))
    );

    // Orphan framings (without an asset, on leaf chapters, or unknown node ids) are rejected with field-named errors.
    let err_title = session
        .set_typography(
            1,
            TypographyPatch {
                title_page_framing: Some(PageArtworkFramingPatch {
                    zoom: Some(1.5),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_title.to_string().contains("title_page_framing"),
        "expected title_page_framing error, got: {err_title}"
    );

    let err_end_clear = session
        .set_typography(
            1,
            TypographyPatch {
                end_page_asset: Some(None),
                end_page_framing: Some(PageArtworkFramingPatch {
                    zoom: Some(2.0),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_end_clear.to_string().contains("end_page_framing"),
        "expected end_page_framing error, got: {err_end_clear}"
    );

    let err_leaf = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_framings: BTreeMap::from([(
                    NodeId(11),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_leaf.to_string().contains("divider_page_framings"),
        "expected divider_page_framings leaf error, got: {err_leaf}"
    );

    let err_unknown = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_framings: BTreeMap::from([(
                    NodeId(9999),
                    Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        ..Default::default()
                    }),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        err_unknown.to_string().contains("divider_page_framings"),
        "expected divider_page_framings unknown-node error, got: {err_unknown}"
    );
}

#[test]
fn rotated_overflowing_artwork_covers_full_page_in_pdf_across_all_quarter_turns() {
    use quire_core::model::{ImageRotation, PageArtworkFit, PageArtworkFramingPatch};

    // Tall 400x800 PNG (1:2 portrait) rotated 90°/270° overflows A5 width in Cover;
    // wide 800x400 PNG overflows A5 width at 0°/180° and height at 90°/270°.
    let tall_png = common::make_png(400, 800);
    let wide_png = common::make_png(800, 400);

    let work = Work {
        metadata: WorkMetadata {
            title: "Rotated Cover Fidelity".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
            children: Vec::new(),
        }],
        assets: AssetStore::default(),
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("tall", "image/png", tall_png));
    assert!(session.ensure_custom_asset("wide", "image/png", wide_png));

    let page = session.get_volume_settings(1).unwrap().layout;
    let page_w_pt = page.trim_width_mm * 72.0 / 25.4;
    let page_h_pt = page.trim_height_mm * 72.0 / 25.4;

    let cases = [
        ("tall", ImageRotation::Deg90, 1.0, 0.0, 0.0),
        ("tall", ImageRotation::Deg90, 1.0, -1.0, 0.0),
        ("tall", ImageRotation::Deg90, 1.0, 1.0, 0.0),
        ("tall", ImageRotation::Deg90, 3.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg180, 1.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg180, 1.0, 1.0, 0.0),
        ("wide", ImageRotation::Deg270, 1.0, 0.0, 0.0),
        ("wide", ImageRotation::Deg270, 1.0, 0.0, 1.0),
    ];

    for (asset, rot, zoom, ox, oy) in cases {
        session
            .set_typography(
                1,
                TypographyPatch {
                    include_title_page: Some(true),
                    title_page_asset: Some(Some(AssetId(asset.into()))),
                    title_page_framing: Some(PageArtworkFramingPatch {
                        fit: Some(PageArtworkFit::Cover),
                        rotation: Some(rot),
                        zoom: Some(zoom),
                        offset_x: Some(ox),
                        offset_y: Some(oy),
                    }),
                    ..Default::default()
                },
            )
            .expect("set rotated cover framing");

        session
            .compile_and_inspect(1)
            .expect("compile book for rotated cover");
        let pdf_bytes = session.compiled_pdf(1).expect("compiled pdf bytes");
        let doc = lopdf::Document::load_mem(pdf_bytes).expect("parse pdf");
        let page1_id = *doc.get_pages().get(&1).expect("page 1");
        let content = doc
            .get_and_decode_page_content(page1_id)
            .expect("decode page 1");

        // Walk PDF graphics state stack (`q`, `Q`, `cm`, `Do`) to find the image's device-space bbox.
        let mut stack: Vec<[f64; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mul = |a: [f64; 6], b: [f64; 6]| -> [f64; 6] {
            [
                b[0] * a[0] + b[1] * a[2],
                b[0] * a[1] + b[1] * a[3],
                b[2] * a[0] + b[3] * a[2],
                b[2] * a[1] + b[3] * a[3],
                b[4] * a[0] + b[5] * a[2] + a[4],
                b[4] * a[1] + b[5] * a[3] + a[5],
            ]
        };
        let mut found_bbox: Option<(f64, f64, f64, f64)> = None;
        for op in &content.operations {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap()),
                "Q" => {
                    if stack.len() > 1 {
                        stack.pop();
                    }
                }
                "cm" if op.operands.len() == 6 => {
                    let nums: Vec<f64> = op
                        .operands
                        .iter()
                        .filter_map(|o| {
                            o.as_float()
                                .map(f64::from)
                                .or_else(|_| o.as_i64().map(|i| i as f64))
                                .ok()
                        })
                        .collect();
                    if nums.len() == 6 {
                        let m = [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]];
                        let top = stack.last_mut().unwrap();
                        *top = mul(*top, m);
                    }
                }
                "Do" => {
                    let m = *stack.last().unwrap();
                    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)];
                    let xs = corners.iter().map(|(x, y)| x * m[0] + y * m[2] + m[4]);
                    let ys = corners.iter().map(|(x, y)| x * m[1] + y * m[3] + m[5]);
                    let min_x = xs.clone().fold(f64::INFINITY, f64::min);
                    let max_x = xs.fold(f64::NEG_INFINITY, f64::max);
                    let min_y = ys.clone().fold(f64::INFINITY, f64::min);
                    let max_y = ys.fold(f64::NEG_INFINITY, f64::max);
                    found_bbox = Some((min_x, min_y, max_x, max_y));
                }
                _ => {}
            }
        }
        let (min_x, min_y, max_x, max_y) =
            found_bbox.expect("expected image Do operator on title page");
        assert!(
            min_x <= 0.5 && max_x >= page_w_pt - 0.5 && min_y <= 0.5 && max_y >= page_h_pt - 0.5,
            "case ({asset}, {rot:?}, zoom={zoom}, ox={ox}, oy={oy}) failed to cover A5 trim ({page_w_pt:.1}x{page_h_pt:.1}pt): got bbox ({min_x:.1}, {min_y:.1})..({max_x:.1}, {max_y:.1})"
        );
        // Verify exact edge alignment when pinned to left (-1), right (+1), or bottom (+1) in PDF coords (y=0 bottom).
        if (ox - (-1.0)).abs() < 1e-6 {
            assert!(
                min_x.abs() < 1.0,
                "ox=-1 must pin left edge to x=0, got min_x={min_x:.2} for ({asset}, {rot:?})"
            );
        }
        if (ox - 1.0).abs() < 1e-6 {
            assert!(
                (max_x - page_w_pt).abs() < 1.0,
                "ox=+1 must pin right edge to page_w, got max_x={max_x:.2} vs {page_w_pt:.2} for ({asset}, {rot:?})"
            );
        }
        if (oy - 1.0).abs() < 1e-6 {
            assert!(
                min_y.abs() < 1.0,
                "oy=+1 must pin bottom edge to y=0, got min_y={min_y:.2} for ({asset}, {rot:?})"
            );
        }
    }
}

#[test]
fn chapter_heading_font_ornament_tracking_and_glyph_coverage_contracts() {
    use std::collections::HashMap;

    use quire_core::diagnostics::{WarningCode, WarningDetail};
    use quire_core::images::ImageRole;
    use quire_core::model::{
        AddedPage, AddedPageKind, AddedPagePosition, AddedPageStart,
        ChapterHeadingOrnamentPosition, ChapterHeadingStyle, ChapterStart, LayoutSpec, MM_TO_PT,
        PageArtworkFraming, PhysicalBook, TextDirection, TocConfig,
    };
    use quire_core::typeset::{PreparedAsset, PreviewFormat, generate_typst_source};

    // 1. Typst heading-font scope: heading font applies to chapter, flow chapter, divider, and
    // Contents headings, and NEVER leaks into running headers, h2..h6 subheadings, or Added Pages.
    let work = Work {
        metadata: WorkMetadata {
            title: "Craft Scope Book".into(),
            authors: vec!["A. Binder".into()],
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: "Part I".into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: "Chapter One".into(),
                    blocks: vec![
                        Block::Heading {
                            level: 2,
                            content: vec![Inline::Text("Subheading".into())],
                            align: None,
                        },
                        Block::paragraph(vec![Inline::Text("Opening prose.".into())]),
                    ],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter Two".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Second chapter.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        ..Default::default()
    };
    let book = PhysicalBook {
        id: 1,
        title: "Craft Scope Book".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: Some("A. Binder".into()),
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: TocConfig {
            enabled: true,
            title: "Contents".into(),
            ..Default::default()
        },
        layout: LayoutSpec {
            font_family: "Liberation Serif".into(),
            chapter_heading_font: Some("DisplayFace".into()),
            chapter_heading_style: ChapterHeadingStyle::Left,
            chapter_heading_ornament_asset: Some(AssetId("orn".into())),
            chapter_heading_ornament_position: ChapterHeadingOrnamentPosition::Above,
            chapter_heading_ornament_height_mm: 8.0,
            chapter_start: ChapterStart::SamePage,
            added_pages: vec![AddedPage {
                id: "ded".into(),
                kind: AddedPageKind::Dedication,
                position: AddedPagePosition::AfterTitle,
                starts_on: AddedPageStart::Recto,
                name: "Dedication".into(),
                heading: Some("For All Binders".into()),
                text: Some("Dedicated text".into()),
                source: None,
                asset_id: None,
                framing: PageArtworkFraming::default(),
                list_in_contents: false,
                enabled: true,
            }],
            ..Default::default()
        },
        imposition: Default::default(),
        paper_caliper_mm: 0.105,
    };
    let prepared = HashMap::from([(
        AssetId("orn".into()),
        PreparedAsset {
            vpath: "/assets/orn.png".into(),
            width_px: Some(400),
            height_px: Some(100),
            intrinsic_size: Some((400.0, 100.0)),
            faded_vpaths: Default::default(),
        },
    )]);
    let leaf_nodes = [&work.tree[0].children[0], &work.tree[0].children[1]];
    let markup = generate_typst_source(&work, &book, &leaf_nodes, &prepared, &BTreeMap::new());
    let expected_font = "font: (\"DisplayFace\", \"Liberation Serif\")";
    let heading_rules_start = markup
        .find("#show heading.where(outlined: true):")
        .expect("heading rules");
    let subheading_start = markup
        .find("#show heading.where(level: 2, outlined: false):")
        .expect("subheading rules");
    let heading_rules_slice = &markup[heading_rules_start..subheading_start];
    // Part divider, chapter-flow, chapter-fresh, and Contents heading all receive heading font (4 occurrences).
    assert_eq!(
        heading_rules_slice.matches(expected_font).count(),
        4,
        "expected DisplayFace on part, flow chapter, fresh chapter, and Contents rules:\n{heading_rules_slice}"
    );
    // Running header, subheadings, and Added Pages must NOT carry DisplayFace.
    assert!(
        !&markup[..heading_rules_start].contains("DisplayFace"),
        "running header / body text must stay in body font"
    );
    assert!(
        !&markup[subheading_start..].contains("DisplayFace"),
        "h2..h6 subheadings and Added Pages must stay in body font"
    );
    // Left alignment gives the ornament a width from its own proportions (32mm x 8mm) inside
    // align(start), never the width of the column.
    assert!(
        heading_rules_slice.contains("align(start)[")
            && heading_rules_slice.contains("let height = calc.min(8mm, ")
            && heading_rules_slice
                .contains("#block(image(\"/assets/orn.png\", width: height * 4, height: height,"),
        "Left heading ornament must be as wide as its proportions inside align(start):\n{heading_rules_slice}"
    );

    // 2. Ornamental + Below replaces the built-in 28mm rule; Ornamental + Above keeps it.
    let mut orn_below_book = book.clone();
    orn_below_book.layout.chapter_heading_style = ChapterHeadingStyle::Ornamental;
    orn_below_book.layout.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Below;
    let orn_below_markup = generate_typst_source(
        &work,
        &orn_below_book,
        &leaf_nodes,
        &prepared,
        &BTreeMap::new(),
    );
    let below_rules = &orn_below_markup[orn_below_markup
        .find("#show heading.where(outlined: true):")
        .unwrap()
        ..orn_below_markup
            .find("#show heading.where(level: 2, outlined: false):")
            .unwrap()];
    assert!(
        !below_rules.contains("#line(length: 28mm"),
        "Ornamental + Below ornament must replace the 28mm hairline rule:\n{below_rules}"
    );
    let mut orn_above_book = orn_below_book.clone();
    orn_above_book.layout.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Above;
    let orn_above_markup = generate_typst_source(
        &work,
        &orn_above_book,
        &leaf_nodes,
        &prepared,
        &BTreeMap::new(),
    );
    let above_rules = &orn_above_markup[orn_above_markup
        .find("#show heading.where(outlined: true):")
        .unwrap()
        ..orn_above_markup
            .find("#show heading.where(level: 2, outlined: false):")
            .unwrap()];
    assert!(
        above_rules.contains("#line(length: 28mm, stroke: 0.45pt)"),
        "Ornamental + Above ornament must keep the 28mm hairline rule below title:\n{above_rules}"
    );

    // 3. Narrow 110mm Pocket trim clamps wide flourish cleanly to body width (84mm).
    let mut pocket_book = book.clone();
    pocket_book.layout.trim_width_mm = 110.0;
    pocket_book.layout.margin_inner_mm = 14.0;
    pocket_book.layout.margin_outer_mm = 12.0;
    pocket_book.layout.chapter_heading_ornament_height_mm = 10.0;
    let wide_prepared = HashMap::from([(
        AssetId("orn".into()),
        PreparedAsset {
            vpath: "/assets/wide.png".into(),
            width_px: Some(400),
            height_px: Some(20),
            intrinsic_size: Some((400.0, 20.0)),
            faded_vpaths: Default::default(),
        },
    )]);
    let pocket_markup = generate_typst_source(
        &work,
        &pocket_book,
        &leaf_nodes,
        &wide_prepared,
        &BTreeMap::new(),
    );
    assert!(
        pocket_markup.contains("calc.min(4.2mm, ") && pocket_markup.contains("width: height * 20,"),
        "wide ornament on 110mm trim must clamp cleanly to 84mm body width"
    );

    // 4. Synthetic asset without intrinsic dims falls back to square 1:1 fit_contain (no #context box).
    let noviewbox_prepared = HashMap::from([(
        AssetId("orn".into()),
        PreparedAsset {
            vpath: "/assets/novb.svg".into(),
            width_px: None,
            height_px: None,
            intrinsic_size: None,
            faded_vpaths: Default::default(),
        },
    )]);
    let novb_markup = generate_typst_source(
        &work,
        &book,
        &leaf_nodes,
        &noviewbox_prepared,
        &BTreeMap::new(),
    );
    assert!(
        novb_markup.contains(
            "#block(image(\"/assets/novb.svg\", width: height * 1, height: height, fit: \"contain\"))"
        ) && !novb_markup.contains("box(width: auto")
            && !novb_markup.contains("#context { let img = image(\"/assets/novb.svg\""),
        "dim-less ornament must fall back to a uniform square fit_contain block image without #context:\n{novb_markup}"
    );

    // 5. Cursive / RTL zero-tracking guard: RTL direction OR cursive-joining heading title emits `tracking: 0pt`.
    let mut rtl_book = book.clone();
    rtl_book.layout.text_direction = TextDirection::Rtl;
    let rtl_markup =
        generate_typst_source(&work, &rtl_book, &leaf_nodes, &prepared, &BTreeMap::new());
    let rtl_rules = &rtl_markup[rtl_markup
        .find("#show heading.where(outlined: true):")
        .unwrap()
        ..rtl_markup
            .find("#show heading.where(level: 2, outlined: false):")
            .unwrap()];
    assert!(
        rtl_rules.contains("tracking: 0pt") && !rtl_rules.contains("tracking: 0.0"),
        "RTL text_direction must zero all heading tracking:\n{rtl_rules}"
    );
    let arabic_work = Work {
        metadata: WorkMetadata {
            title: "Mixed Script".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "الفصل الأول".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Body text.".into())])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let ltr_arabic_book = PhysicalBook {
        id: 1,
        title: "Mixed Script".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: TocConfig::default(),
        layout: LayoutSpec {
            text_direction: TextDirection::Ltr,
            ..Default::default()
        },
        imposition: Default::default(),
        paper_caliper_mm: 0.105,
    };
    let ar_nodes = [&arabic_work.tree[0]];
    let ar_markup = generate_typst_source(
        &arabic_work,
        &ltr_arabic_book,
        &ar_nodes,
        &HashMap::new(),
        &BTreeMap::new(),
    );
    let ar_rules = &ar_markup[ar_markup
        .find("#show heading.where(outlined: true):")
        .unwrap()
        ..ar_markup
            .find("#show heading.where(level: 2, outlined: false):")
            .unwrap()];
    assert!(
        ar_rules.contains("tracking: 0pt") && !ar_rules.contains("tracking: 0.0"),
        "Arabic heading title under LTR must zero all heading tracking:\n{ar_rules}"
    );

    // 6. Full PDF compile + SVG preview parity + actual PDF Do image x-position for Left vs Centered
    // + unreadable ornament fallback + heading font fallback + heading missing-glyph warnings!
    let Some(mut test_fonts) = common::load_test_font() else {
        return;
    };
    let loaded_family = test_fonts.families()[0].clone();
    let dejavu_bytes = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf").ok();
    let dejavu_loaded = dejavu_bytes
        .as_ref()
        .is_some_and(|bytes| test_fonts.add_font_bytes(bytes.clone()) > 0);
    // Pick a character guaranteed missing from the loaded heading font (`Liberation Serif`) and
    // covered by `DejaVu Serif` when available on host (proving heading-font missing glyphs still
    // warn even when the body font covers the glyph!).
    let probe_chars = ['א', 'ب', 'ა', 'Ա', '♠', '♣', '♦', '♥', '★', '漢'];
    let heading_only_missing = if dejavu_loaded {
        probe_chars
            .into_iter()
            .find(|&ch| {
                test_fonts.family_has_glyph("DejaVu Serif", ch)
                    && !test_fonts.family_has_glyph(&loaded_family, ch)
            })
            .or_else(|| {
                probe_chars
                    .into_iter()
                    .find(|&ch| !test_fonts.family_has_glyph(&loaded_family, ch))
            })
    } else {
        probe_chars
            .into_iter()
            .find(|&ch| !test_fonts.family_has_glyph(&loaded_family, ch))
    }
    .expect("test font must lack at least one probe glyph");
    let body_covers_probe =
        dejavu_loaded && test_fonts.family_has_glyph("DejaVu Serif", heading_only_missing);

    let mut compile_assets = AssetStore::default();
    compile_assets.insert("bad-orn", "image/png", b"not-a-valid-png".to_vec());
    let compile_work = Work {
        metadata: WorkMetadata {
            title: "Heading Hooks".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: format!("Chapter {heading_only_missing} One"),
            blocks: vec![Block::paragraph(vec![Inline::Text(
                "Some crisp bookbinding prose for layout verification. ".repeat(12),
            )])],
            children: Vec::new(),
        }],
        assets: compile_assets,
        ..Default::default()
    };
    let Some(mut sess) = common::make_session(compile_work, true) else {
        return;
    };
    if let Some(bytes) = dejavu_bytes {
        sess.add_font_bytes(bytes);
    }
    sess.add_custom_asset("flourish", "image/png", common::make_png(400, 100))
        .unwrap();

    // 6a. Left-aligned ornament compiles and places Do image flush with inner left margin on recto page.
    let extract_first_do_min_x = |pdf_bytes: &[u8]| -> f64 {
        let doc = lopdf::Document::load_mem(pdf_bytes).expect("valid PDF");
        let pages = doc.get_pages();
        let last_page_id = *pages.values().last().expect("page");
        let content = doc
            .get_and_decode_page_content(last_page_id)
            .expect("decode page content");
        let mut stack: Vec<[f64; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mul = |a: [f64; 6], b: [f64; 6]| -> [f64; 6] {
            [
                b[0] * a[0] + b[1] * a[2],
                b[0] * a[1] + b[1] * a[3],
                b[2] * a[0] + b[3] * a[2],
                b[2] * a[1] + b[3] * a[3],
                b[4] * a[0] + b[5] * a[2] + a[4],
                b[4] * a[1] + b[5] * a[3] + a[5],
            ]
        };
        for op in &content.operations {
            match op.operator.as_str() {
                "q" => stack.push(*stack.last().unwrap()),
                "Q" if stack.len() > 1 => {
                    stack.pop();
                }
                "cm" if op.operands.len() == 6 => {
                    let nums: Vec<f64> = op
                        .operands
                        .iter()
                        .filter_map(|o| {
                            o.as_float()
                                .map(f64::from)
                                .or_else(|_| o.as_i64().map(|i| i as f64))
                                .ok()
                        })
                        .collect();
                    if nums.len() == 6 {
                        let top = stack.last_mut().unwrap();
                        *top = mul(*top, [nums[0], nums[1], nums[2], nums[3], nums[4], nums[5]]);
                    }
                }
                "Do" => {
                    let m = *stack.last().unwrap();
                    let xs = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
                        .into_iter()
                        .map(|(x, y)| x * m[0] + y * m[2] + m[4]);
                    return xs.fold(f64::INFINITY, f64::min);
                }
                _ => {}
            }
        }
        panic!("expected Do operator for heading ornament");
    };

    sess.set_typography(
        1,
        TypographyPatch {
            include_title_page: Some(false),
            font_family: Some(if dejavu_loaded {
                "DejaVu Serif".into()
            } else {
                loaded_family.clone()
            }),
            chapter_heading_font: Some(Some(loaded_family.clone())),
            chapter_heading_style: Some(ChapterHeadingStyle::Left),
            chapter_heading_ornament_asset: Some(Some(AssetId("flourish".into()))),
            chapter_heading_ornament_position: Some(ChapterHeadingOrnamentPosition::Below),
            chapter_heading_ornament_height_mm: Some(8.0),
            ..Default::default()
        },
    )
    .unwrap();
    let left_diag = sess.compile_and_inspect(1).unwrap();
    // Loaded heading font missing symbol emits ChapterHeadingFontMissingGlyphs with WarningCode::General
    // (never WarningCode::MissingGlyphs, since the body font renders fallback glyphs cleanly).
    assert!(
        left_diag.structured_warnings.iter().any(|w| {
            w.code == WarningCode::General
                && matches!(
                    &w.detail,
                    Some(WarningDetail::ChapterHeadingFontMissingGlyphs {
                        font_family,
                        count: 1,
                        ..
                    }) if font_family == &loaded_family
                )
        }),
        "expected General ChapterHeadingFontMissingGlyphs for missing symbol: {:?}",
        left_diag.structured_warnings
    );
    if body_covers_probe {
        assert!(
            !left_diag
                .structured_warnings
                .iter()
                .any(|w| w.code == WarningCode::MissingGlyphs),
            "body font covers the symbol so WarningCode::MissingGlyphs must not fire: {:?}",
            left_diag.structured_warnings
        );
    }

    let left_pdf = sess.compiled_pdf(1).unwrap().to_vec();
    let left_min_x = extract_first_do_min_x(&left_pdf);
    let inner_margin_pt = 18.0 * MM_TO_PT;
    assert!(
        (left_min_x - inner_margin_pt).abs() < 2.0,
        "Left heading ornament must sit flush at inner margin ({inner_margin_pt:.1}pt), got {left_min_x:.1}pt"
    );

    // Single-chapter SVG preview must include the ornament identically (`collect_needed_assets` parity).
    let svg_prev = sess
        .preview_chapter(1, Some(NodeId(1)), 1, PreviewFormat::Svg)
        .unwrap();
    assert!(
        svg_prev.svgs[0].contains("<image"),
        "single-chapter SVG preview must render chapter_heading_ornament_asset"
    );

    // 6b. Centered ornament sits centered inside body column (well past left margin).
    sess.set_typography(
        1,
        TypographyPatch {
            chapter_heading_style: Some(ChapterHeadingStyle::Centered),
            ..Default::default()
        },
    )
    .unwrap();
    sess.compile_and_inspect(1).unwrap();
    let centered_pdf = sess.compiled_pdf(1).unwrap().to_vec();
    let centered_min_x = extract_first_do_min_x(&centered_pdf);
    assert!(
        centered_min_x > left_min_x + 30.0,
        "Centered heading ornament ({centered_min_x:.1}pt) must sit significantly right of Left ({left_min_x:.1}pt)"
    );

    // 6c. Unloaded heading font + unreadable ornament fall back cleanly with structured warnings.
    sess.set_typography(
        1,
        TypographyPatch {
            chapter_heading_font: Some(Some("NoSuchDisplayFont".into())),
            chapter_heading_ornament_asset: Some(Some(AssetId("bad-orn".into()))),
            ..Default::default()
        },
    )
    .unwrap();
    let fallback_diag = sess.compile_and_inspect(1).unwrap();
    assert!(
        fallback_diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::ChapterHeadingFontFallback { requested_font })
                if requested_font == "NoSuchDisplayFont"
        )),
        "expected ChapterHeadingFontFallback warning: {:?}",
        fallback_diag.structured_warnings
    );
    assert!(
        fallback_diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::UnreadableLayoutAsset {
                role: ImageRole::ChapterHeadingOrnament,
                asset_id,
                ..
            }) if asset_id == "bad-orn"
        )),
        "expected UnreadableLayoutAsset(ChapterHeadingOrnament) warning: {:?}",
        fallback_diag.structured_warnings
    );
}

#[test]
fn flow_chapter_heading_ornament_never_splits_across_page_break() {
    use std::collections::HashMap;

    use quire_core::impose::ImpositionSpec;
    use quire_core::model::{
        ChapterHeadingOrnamentPosition, ChapterStart, LayoutSpec, PhysicalBook, TocConfig,
    };
    use quire_core::typeset::{
        PreparedAsset, compile_document_with_library, generate_typst_source, new_library,
    };
    use typst::layout::{Frame, FrameItem};

    fn count_frame_images(frame: &Frame) -> usize {
        let mut count = 0;
        for (_, item) in frame.items() {
            match item {
                FrameItem::Image(..) => count += 1,
                FrameItem::Group(group) => count += count_frame_images(&group.frame),
                _ => {}
            }
        }
        count
    }

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();
    let mut extra_assets = AssetStore::default();
    extra_assets.insert("flourish", "image/png", common::make_png(400, 100));

    // Confirm markup puts `breakable: false` only on `<quire-chapter-heading-flow>`, leaving
    // the fresh-page branch unaffected.
    let probe_work = Work {
        metadata: WorkMetadata {
            title: "Flow Break Check".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![Block::paragraph(vec![Inline::Text("Prose.".into())])],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    let probe_book = PhysicalBook {
        id: 1,
        title: "Flow Break Check".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: TocConfig::default(),
        layout: LayoutSpec {
            include_title_page: false,
            chapter_start: ChapterStart::SamePage,
            chapter_heading_ornament_asset: Some(AssetId("flourish".into())),
            chapter_heading_ornament_height_mm: 18.0,
            ..Default::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: 0.105,
    };
    let prepared = HashMap::from([(
        AssetId("flourish".into()),
        PreparedAsset {
            vpath: "/assets/flourish.png".into(),
            width_px: Some(400),
            height_px: Some(100),
            intrinsic_size: Some((400.0, 100.0)),
            faded_vpaths: Default::default(),
        },
    )]);
    let probe_markup = generate_typst_source(
        &probe_work,
        &probe_book,
        &[&probe_work.tree[0]],
        &prepared,
        &BTreeMap::new(),
    );
    let rules_start = probe_markup
        .find("#show heading.where(outlined: true):")
        .expect("outlined heading rules");
    let flow_idx = probe_markup[rules_start..]
        .find("<quire-chapter-heading-flow>")
        .map(|off| rules_start + off)
        .expect("flow branch");
    let fresh_idx = probe_markup[flow_idx..]
        .find("} else {")
        .map(|off| flow_idx + off)
        .expect("fresh branch");
    let end_idx = probe_markup[fresh_idx..]
        .find("#show heading.where(level: 1, outlined: false):")
        .map(|off| fresh_idx + off)
        .expect("end of outlined heading rule");
    let flow_branch = &probe_markup[flow_idx..fresh_idx];
    let fresh_branch = &probe_markup[fresh_idx..end_idx];
    assert!(
        flow_branch.contains("sticky: true, breakable: false"),
        "flow chapter heading block must be unbreakable:\n{flow_branch}"
    );
    assert!(
        !fresh_branch.contains("breakable: false"),
        "fresh-page chapter heading block must stay breakable:\n{fresh_branch}"
    );

    for position in [
        ChapterHeadingOrnamentPosition::Above,
        ChapterHeadingOrnamentPosition::Below,
    ] {
        let mut saw_on_page_1 = false;
        let mut saw_on_page_2 = false;
        for filler_paras in 10..=26 {
            let mut ch1_blocks: Vec<Block> = (0..filler_paras)
                .map(|i| {
                    Block::paragraph(vec![Inline::Text(format!(
                        "Filler paragraph {i} with steady measure for bottom-of-page flow testing."
                    ))])
                })
                .collect();
            ch1_blocks.push(Block::paragraph(vec![Inline::Text(
                "Final closing sentence of the first chapter.".into(),
            )]));
            let work = Work {
                metadata: WorkMetadata {
                    title: "Flow Chapter Ornament Book".into(),
                    ..Default::default()
                },
                tree: vec![
                    LiteraryNode {
                        id: NodeId(1),
                        kind: NodeKind::Chapter,
                        title: "Opening Chapter".into(),
                        blocks: ch1_blocks,
                        children: Vec::new(),
                    },
                    LiteraryNode {
                        id: NodeId(2),
                        kind: NodeKind::Chapter,
                        title: "Flowing Second Chapter".into(),
                        blocks: vec![Block::paragraph(vec![Inline::Text(
                            "Opening prose of the second chapter stays attached to its heading."
                                .into(),
                        )])],
                        children: Vec::new(),
                    },
                ],
                ..Default::default()
            };
            let book = PhysicalBook {
                id: 1,
                title: "Flow Chapter Ornament Book".into(),
                subtitle: None,
                subtitle_pattern: None,
                author_line: None,
                node_ids: vec![NodeId(1), NodeId(2)],
                toc: TocConfig::default(),
                layout: LayoutSpec {
                    include_title_page: false,
                    running_headers: false,
                    chapter_start: ChapterStart::SamePage,
                    chapter_break_space_mm: 6.0,
                    chapter_heading_ornament_asset: Some(AssetId("flourish".into())),
                    chapter_heading_ornament_position: position,
                    chapter_heading_ornament_height_mm: 18.0,
                    ..Default::default()
                },
                imposition: ImpositionSpec::default(),
                paper_caliper_mm: 0.105,
            };
            let (doc, _, _) = compile_document_with_library(
                &work,
                &book,
                &fonts,
                &library,
                &extra_assets,
                &BTreeMap::new(),
                &book.imposition,
            )
            .expect("compile flow chapter heading book");

            let ch2_page = doc
                .pages()
                .iter()
                .position(|p| {
                    common::extract_frame_lines(&p.frame, 0.0, 1000.0)
                        .iter()
                        .any(|line| line.text.contains("Flowing Second Chapter"))
                })
                .expect("chapter 2 heading must appear on a page");
            let img_counts: Vec<usize> = doc
                .pages()
                .iter()
                .map(|p| count_frame_images(&p.frame))
                .collect();

            if ch2_page == 0 {
                saw_on_page_1 = true;
                assert_eq!(
                    img_counts[0], 2,
                    "both chapter ornaments must sit on page 1 when Ch2 fits ({position:?}, filler={filler_paras}): {img_counts:?}"
                );
                assert!(
                    img_counts.iter().skip(1).all(|&c| c == 0),
                    "no ornament may spill onto page 2 when Ch2 title is on page 1 ({position:?}, filler={filler_paras}): {img_counts:?}"
                );
            } else {
                saw_on_page_2 = true;
                assert_eq!(
                    img_counts[0],
                    1,
                    "Ch2 ornament must move with Ch2 title to page {} instead of stranding on page 1 ({position:?}, filler={filler_paras}): {img_counts:?}",
                    ch2_page + 1
                );
                assert_eq!(
                    img_counts[ch2_page],
                    1,
                    "Ch2 ornament must appear on the exact same page {} as Ch2 title ({position:?}, filler={filler_paras}): {img_counts:?}",
                    ch2_page + 1
                );
            }
        }
        assert!(
            saw_on_page_1 && saw_on_page_2,
            "sweep for {position:?} must cross the bottom-of-page boundary (p1={saw_on_page_1}, p2={saw_on_page_2})"
        );
    }
}

#[test]
fn mixed_script_volume_zero_heading_tracking_parity_across_compile_and_previews() {
    use quire_core::impose::ImpositionSpec;
    use quire_core::model::{LayoutSpec, PhysicalBook, TextDirection, TocConfig};
    use quire_core::typeset::{
        MemoryProfile, PreviewFormat, compile_document_with_library, new_library,
        preview_chapter_window, preview_divider_page,
    };

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let make_work = |part_title: &str, ch1_title: &str| Work {
        metadata: WorkMetadata {
            title: "Mixed Script Parity".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(10),
            kind: NodeKind::Part,
            title: part_title.into(),
            blocks: Vec::new(),
            children: vec![
                LiteraryNode {
                    id: NodeId(1),
                    kind: NodeKind::Chapter,
                    title: ch1_title.into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Opening chapter prose.".into(),
                    )])],
                    children: Vec::new(),
                },
                LiteraryNode {
                    id: NodeId(2),
                    kind: NodeKind::Chapter,
                    title: "Chapter Two".into(),
                    blocks: vec![Block::paragraph(vec![Inline::Text(
                        "Latin second chapter prose.".into(),
                    )])],
                    children: Vec::new(),
                },
            ],
        }],
        ..Default::default()
    };

    let make_book = |toc_enabled: bool, toc_title: &str| PhysicalBook {
        id: 1,
        title: "Mixed Script Parity".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: TocConfig {
            enabled: toc_enabled,
            title: toc_title.into(),
            ..Default::default()
        },
        layout: LayoutSpec {
            include_title_page: false,
            text_direction: TextDirection::Ltr,
            ..Default::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: 0.105,
    };

    let latin_work = make_work("Part One", "Chapter One");
    let mixed_ch_work = make_work("Part One", "الفصل الأول");
    let mixed_part_work = make_work("الجزء الأول", "Chapter One");
    let plain_book = make_book(false, "Contents");
    let arabic_toc_book = make_book(true, "الفهرس");

    // 1. Full compile (`compile_book` path): in the mixed-script volume, both Latin "Part One"
    //    and Latin "Chapter Two" render with `tracking: 0pt` (measurably narrower than all-Latin).
    let find_heading_width = |work: &Work, book: &PhysicalBook, needle: &str| -> f64 {
        let (doc, _, _) = compile_document_with_library(
            work,
            book,
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            &book.imposition,
        )
        .expect("compile volume");
        doc.pages()
            .iter()
            .find_map(|p| {
                common::extract_frame_lines(&p.frame, 0.0, 1000.0)
                    .into_iter()
                    .find(|l| l.text.contains(needle))
                    .map(|l| l.max_x_pt - l.min_x_pt)
            })
            .unwrap_or_else(|| panic!("missing heading '{needle}'"))
    };
    let latin_part_w = find_heading_width(&latin_work, &plain_book, "Part One");
    let mixed_part_w = find_heading_width(&mixed_ch_work, &plain_book, "Part One");
    assert!(
        mixed_part_w + 3.0 < latin_part_w,
        "mixed-script compile must zero Part tracking (mixed={mixed_part_w:.2}pt vs latin={latin_part_w:.2}pt)"
    );
    let latin_ch2_w = find_heading_width(&latin_work, &plain_book, "Chapter Two");
    let mixed_ch2_w = find_heading_width(&mixed_ch_work, &plain_book, "Chapter Two");
    assert!(
        mixed_ch2_w + 3.0 < latin_ch2_w,
        "mixed-script compile must zero Chapter Two tracking (mixed={mixed_ch2_w:.2}pt vs latin={latin_ch2_w:.2}pt)"
    );

    // 2. Single-chapter preview (`preview_chapter_window`) of Latin Chapter Two in a volume with
    //    an Arabic chapter, Arabic Part divider, or Arabic TOC title must match zero-tracking
    //    identically and differ from the all-Latin control book.
    let preview_ch2 = |work: &Work, book: &PhysicalBook| {
        preview_chapter_window(
            work,
            book,
            &work.tree[0].children[1],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            1,
            0,
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("preview chapter 2")
        .svgs
    };
    let latin_ch2_svg = preview_ch2(&latin_work, &plain_book);
    let mixed_ch_ch2_svg = preview_ch2(&mixed_ch_work, &plain_book);
    let mixed_part_ch2_svg = preview_ch2(&mixed_part_work, &plain_book);
    let arabic_toc_ch2_svg = preview_ch2(&latin_work, &arabic_toc_book);
    assert_eq!(
        mixed_ch_ch2_svg, mixed_part_ch2_svg,
        "Arabic chapter vs Arabic Part divider must produce identical zero-tracked Ch2 preview"
    );
    assert_eq!(
        mixed_ch_ch2_svg, arabic_toc_ch2_svg,
        "Arabic chapter vs Arabic TOC title must produce identical zero-tracked Ch2 preview"
    );
    assert_ne!(
        mixed_ch_ch2_svg, latin_ch2_svg,
        "mixed-script Ch2 preview must drop positive tracking compared to all-Latin book"
    );

    // 3. Divider preview (`preview_divider_page`) of Latin "Part One" in a volume with an Arabic
    //    chapter or Arabic TOC title must likewise emit zero tracking matching full compile.
    let preview_part1 = |work: &Work, book: &PhysicalBook| {
        preview_divider_page(
            work,
            book,
            &work.tree[0],
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            PreviewFormat::Svg,
            MemoryProfile::Balanced,
        )
        .expect("preview divider")
        .svgs
    };
    let latin_div_svg = preview_part1(&latin_work, &plain_book);
    let mixed_ch_div_svg = preview_part1(&mixed_ch_work, &plain_book);
    let arabic_toc_div_svg = preview_part1(&latin_work, &arabic_toc_book);
    assert_eq!(
        mixed_ch_div_svg, arabic_toc_div_svg,
        "Arabic chapter vs Arabic TOC must produce identical zero-tracked Part divider preview"
    );
    assert_ne!(
        mixed_ch_div_svg, latin_div_svg,
        "mixed-script Part divider preview must drop positive tracking compared to all-Latin book"
    );
}

/// A monospace font that is not loaded raises one fallback warning, and only for a book that holds
/// preformatted text; a loaded monospace font compiles without it. Typst never adds its own untyped
/// warning for the same font.
#[test]
fn unloaded_monospace_font_warns_only_when_the_book_has_preformatted_text() {
    use quire_core::diagnostics::WarningDetail;
    let code = Block::Preformatted {
        content: vec![
            Inline::Text("let x = 1;".into()),
            Inline::LineBreak,
            Inline::Text("    x".into()),
        ],
        language: None,
    };
    let prose = Block::paragraph(vec![Inline::Text("Prose only.".into())]);
    for (blocks, font, expect_warning) in [
        (vec![prose.clone(), code.clone()], "NoSuchMono", true),
        (vec![prose.clone()], "NoSuchMono", false),
        (vec![code], "Liberation Serif", false),
    ] {
        let work = Work {
            metadata: WorkMetadata {
                title: "Code Font".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "One".into(),
                blocks,
                children: Vec::new(),
            }],
            ..Default::default()
        };
        let Some(mut session) = common::make_session(work, true) else {
            return;
        };
        session
            .set_typography(
                1,
                TypographyPatch {
                    monospace_font: Some(Some(font.into())),
                    ..Default::default()
                },
            )
            .unwrap();
        let diag = session.compile_and_inspect(1).unwrap();
        let warnings: Vec<_> = diag
            .structured_warnings
            .iter()
            .filter(|w| matches!(&w.detail, Some(WarningDetail::MonospaceFontFallback { .. })))
            .collect();
        assert_eq!(
            warnings.len(),
            usize::from(expect_warning),
            "{font}: {:?}",
            diag.structured_warnings
        );
        if let Some(w) = warnings.first() {
            assert!(matches!(
                &w.detail,
                Some(WarningDetail::MonospaceFontFallback { requested_font }) if requested_font == font
            ));
        }
        assert!(
            !diag
                .structured_warnings
                .iter()
                .any(|w| w.message.contains("unknown font family")),
            "{font}: {:?}",
            diag.structured_warnings
        );
    }
}

/// Every optional font slot (monospace, chapter heading, drop cap) set to a family that is not loaded
/// raises exactly its own structured fallback warning and nothing else: the text falls back to
/// the body font without Typst reporting the same cause again as an untyped warning. The same
/// slot set to the loaded body family raises no warning.
#[test]
fn an_unloaded_optional_font_raises_exactly_one_structured_warning() {
    use quire_core::diagnostics::WarningDetail;
    #[derive(Clone, Copy, Debug)]
    enum Slot {
        Code,
        ChapterHeading,
        DropCap,
    }
    let opening = "The binder trimmed the folded sheets and sewed each signature by hand, then \
                   glued the spine and pressed the book overnight.";
    let work = Work {
        metadata: WorkMetadata {
            title: "Optional Fonts".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "One".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text(opening.into())]),
                Block::Preformatted {
                    content: vec![
                        Inline::Text("let x = 1;".into()),
                        Inline::LineBreak,
                        Inline::Text("    x".into()),
                    ],
                    language: None,
                },
            ],
            children: Vec::new(),
        }],
        ..Default::default()
    };
    for slot in [Slot::Code, Slot::ChapterHeading, Slot::DropCap] {
        for (font, loaded) in [("NoSuchFace", false), ("Liberation Serif", true)] {
            let Some(mut session) = common::make_session(work.clone(), true) else {
                return;
            };
            let patch = match slot {
                Slot::Code => TypographyPatch {
                    monospace_font: Some(Some(font.into())),
                    ..Default::default()
                },
                Slot::ChapterHeading => TypographyPatch {
                    chapter_heading_font: Some(Some(font.into())),
                    ..Default::default()
                },
                Slot::DropCap => TypographyPatch {
                    drop_cap: Some(DropCapStyle::Typographic {
                        font_family: Some(font.into()),
                        lines: 3,
                        gap_mm: 1.0,
                    }),
                    ..Default::default()
                },
            };
            session.set_typography(1, patch).unwrap();
            let diag = session.compile_and_inspect(1).unwrap();
            let font_warnings: Vec<_> = diag
                .structured_warnings
                .iter()
                .filter(|w| {
                    !matches!(
                        &w.detail,
                        Some(WarningDetail::MonospaceFontNotFixedPitch { .. })
                    ) && (w.message.contains(font)
                        || matches!(
                            &w.detail,
                            Some(
                                WarningDetail::MonospaceFontFallback { .. }
                                    | WarningDetail::ChapterHeadingFontFallback { .. }
                                    | WarningDetail::DropCapFontFallback { .. }
                            )
                        ))
                })
                .collect();
            let expected = |w: &&quire_core::diagnostics::StructuredWarning| match slot {
                Slot::Code => matches!(
                    &w.detail,
                    Some(WarningDetail::MonospaceFontFallback { requested_font }) if requested_font == font
                ),
                Slot::ChapterHeading => matches!(
                    &w.detail,
                    Some(WarningDetail::ChapterHeadingFontFallback { requested_font })
                        if requested_font == font
                ),
                Slot::DropCap => matches!(
                    &w.detail,
                    Some(WarningDetail::DropCapFontFallback { requested_font })
                        if requested_font == font
                ),
            };
            if loaded {
                assert!(font_warnings.is_empty(), "{slot:?}: {font_warnings:?}");
                if matches!(slot, Slot::Code) {
                    assert!(
                        diag.structured_warnings.iter().any(|w| matches!(
                            &w.detail,
                            Some(WarningDetail::MonospaceFontNotFixedPitch { font_family })
                                if font_family == font
                        )),
                        "proportional font selected as monospace_font must warn: {:?}",
                        diag.structured_warnings
                    );
                }
            } else {
                assert_eq!(font_warnings.len(), 1, "{slot:?}: {font_warnings:?}");
                assert!(expected(&font_warnings[0]), "{slot:?}: {font_warnings:?}");
            }
            assert!(
                !diag
                    .structured_warnings
                    .iter()
                    .any(|w| w.message.contains("unknown font family")),
                "{slot:?} {font}: {:?}",
                diag.structured_warnings
            );
        }
    }
}

#[test]
fn behind_heading_ornament_that_cannot_be_faded_emits_structured_warning() {
    use quire_core::diagnostics::WarningDetail;
    use quire_core::model::ChapterHeadingOrnamentPosition;

    let Some(mut session) = common::make_session(
        Work {
            metadata: WorkMetadata {
                title: "Fade Warning".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Opening".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text("Body prose.".into())])],
                children: Vec::new(),
            }],
            ..Default::default()
        },
        true,
    ) else {
        return;
    };
    // Self-closing SVG has no inner children for `fade_svg` to wrap in `<g opacity="...">`, so
    // `fade_image_for_print` returns `None` while the SVG remains valid for Typst.
    let self_closing_svg = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"/>"#;
    session
        .add_custom_asset(
            "ornaments/unfadeable.svg",
            "image/svg+xml",
            self_closing_svg.to_vec(),
        )
        .unwrap();
    session
        .set_typography(
            1,
            TypographyPatch {
                chapter_heading_ornament_asset: Some(Some(AssetId(
                    "ornaments/unfadeable.svg".into(),
                ))),
                chapter_heading_ornament_position: Some(ChapterHeadingOrnamentPosition::Behind),
                chapter_heading_ornament_opacity: Some(0.25),
                ..Default::default()
            },
        )
        .unwrap();
    let diag = session.compile_and_inspect(1).unwrap();
    assert!(
        diag.structured_warnings.iter().any(|w| matches!(
            &w.detail,
            Some(WarningDetail::HeadingOrnamentNotFaded { asset_id, .. })
                if asset_id == "ornaments/unfadeable.svg"
        )),
        "expected HeadingOrnamentNotFaded warning, got: {:?}",
        diag.structured_warnings
    );
}
