use std::collections::BTreeMap;

use quire_core::images::DpiSeverity;
use quire_core::model::{
    AssetId, AssetStore, Block, DropCapStyle, ImagePlacement, Inline, LiteraryNode, NodeId,
    NodeKind, Work, WorkMetadata,
};
use quire_core::session::TypographyPatch;

use crate::common;

#[test]
fn layout_artwork_dpi_warnings_cover_every_role_before_and_after_compile() {
    use quire_core::images::ImageRole;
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
                include_title_page: Some(true),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(true),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(10), Some(aid("divider-lowres")))]),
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
    let ornament = find(ImageRole::SceneBreak, "orn-lowres");
    assert_eq!(ornament.severity, DpiSeverity::Critical);
    assert!(
        ornament
            .note
            .as_deref()
            .unwrap()
            .contains("ornament height")
    );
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
    // end page print no artwork either.
    session
        .set_typography(
            2,
            TypographyPatch {
                include_title_page: Some(false),
                title_page_asset: Some(Some(aid("page-lowres"))),
                include_end_page: Some(false),
                end_page_asset: Some(Some(aid("end-lowres"))),
                divider_page_assets: BTreeMap::from([(NodeId(20), Some(aid("divider-lowres")))]),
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

    let page_w_pt = 148.0 * 72.0 / 25.4;
    let page_h_pt = 210.0 * 72.0 / 25.4;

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
