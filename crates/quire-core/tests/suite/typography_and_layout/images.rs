use std::collections::BTreeMap;

use quire_core::images::{
    DpiSeverity, effective_inline_box_mm, effective_inline_width_mm, inspect_image,
    prepare_image_for_print,
};
use quire_core::impose::ImpositionSpec;
use quire_core::model::{
    Asset, AssetId, AssetStore, Block, DEFAULT_PAPER_CALIPER_MM, ImagePlacement, ImageSpec,
    ImageSpecPatch, Inline, LayoutSpec, LiteraryNode, NodeId, NodeKind, PhysicalBook, TocConfig,
    Work, WorkMetadata,
};
use quire_core::session::TypographyPatch;
use quire_core::typeset::{compile_document_with_library, new_library};

use crate::common;

#[test]
fn vector_illustrations_report_the_printed_width_without_a_raster_limit() {
    use quire_core::images::{ImageHeldBy, effective_inline_box_f64, inspect_image_with_caption};
    use quire_core::model::{ImageRotation, bounds};

    let layout = LayoutSpec::default();
    let body_w = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
    let body_h = layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm;
    let id = AssetId("vector".into());
    for (w, h) in [(29.5, 972.5), (120.0, 120.0), (760.0, 56.5)] {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}"/></svg>"#
        );
        let asset = Asset::new("image/svg+xml", svg.into_bytes());
        let dims = asset.cached_intrinsic_dims().unwrap().aspect_dims();
        for rotation in [
            ImageRotation::Deg0,
            ImageRotation::Deg90,
            ImageRotation::Deg180,
            ImageRotation::Deg270,
        ] {
            for width_percent in [
                bounds::IMAGE_WIDTH_MIN_PCT,
                bounds::IMAGE_WIDTH_DEFAULT_PCT,
                bounds::IMAGE_WIDTH_MAX_PCT,
            ] {
                let spec = ImageSpec {
                    rotation,
                    width_percent,
                    ..Default::default()
                };
                for caption in [None, Some("On the river".to_string())] {
                    let (width, _) = effective_inline_box_f64(
                        Some(dims),
                        None,
                        body_w,
                        body_h,
                        &spec,
                        caption.is_some(),
                    );
                    let diag = inspect_image_with_caption(&id, &asset, &spec, &layout, caption);
                    assert_eq!(diag.effective_dpi, None);
                    assert_eq!(diag.severity, DpiSeverity::Ok);
                    assert!(diag.width_px.is_none() && diag.height_px.is_none());
                    let limits = diag.limits.unwrap();
                    assert_eq!(limits.svg_viewport, Some(dims));
                    assert!(limits.plate_frame_mm.is_none() && limits.width_pct_minimum.is_none());
                    let printed = diag.effective_width_percent.expect("measured inline width");
                    assert!((printed * body_w / 100. - width).abs() < 1e-9);
                    assert!(
                        (printed - width_percent.min(limits.width_pct_page_height.unwrap())).abs()
                            < 1e-9
                    );
                    assert_eq!(
                        limits.held_by,
                        if printed + 1e-9 < width_percent {
                            ImageHeldBy::PageHeight
                        } else {
                            ImageHeldBy::None
                        }
                    );
                    assert!(
                        limits
                            .dpi_marks
                            .iter()
                            .all(|m| m.width_pct.is_none() && m.zoom.is_none())
                    );
                }
            }
        }
    }
}

#[test]
fn each_caption_reports_its_own_clip_box_and_the_other_inline_height_budget() {
    use quire_core::images::{inspect_image_with_caption, plate_frame_mm_with_caption};
    use quire_core::model::PageArtworkFit;

    let layout = LayoutSpec::default();
    let vector = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 480"><path d="M0 0h32v480z"/></svg>"#;
    for asset in [
        Asset::new("image/png", common::make_png(32, 480)),
        Asset::new("image/svg+xml", vector.to_vec()),
    ] {
        let measure = |spec: &ImageSpec, caption: Option<&str>| {
            inspect_image_with_caption(
                &AssetId("figure".into()),
                &asset,
                spec,
                &layout,
                caption.map(str::to_owned),
            )
            .limits
            .unwrap()
        };
        let inline = ImageSpec::default();
        let plain = measure(&inline, None);
        let captioned = measure(&inline, Some("The valley"));
        assert_eq!(
            plain.width_pct_caption_toggle,
            captioned.width_pct_page_height
        );
        assert_eq!(
            captioned.width_pct_caption_toggle,
            plain.width_pct_page_height
        );
        assert!(captioned.width_pct_page_height < plain.width_pct_page_height);
        for plate_fit in [
            PageArtworkFit::Margins,
            PageArtworkFit::Contain,
            PageArtworkFit::Cover,
        ] {
            let spec = ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                plate_fit,
                ..Default::default()
            };
            let long = "The stones of the valley. ".repeat(40);
            for caption in [None, Some("The valley"), Some(long.as_str())] {
                let limits = measure(&spec, caption);
                assert_eq!(
                    limits.plate_frame_mm,
                    Some(plate_frame_mm_with_caption(&layout, plate_fit, caption).0)
                );
                assert!(
                    limits.width_pct_page_height.is_none()
                        && limits.width_pct_caption_toggle.is_none()
                );
            }
        }
    }
}

#[test]
fn dpi_marks_predict_measured_resolution_across_drags_and_rotations() {
    use quire_core::images::{classify_dpi, compute_effective_dpi};
    use quire_core::model::{ImageRotation, PageArtworkFit};

    let layout = LayoutSpec::default();
    let id = AssetId("rule".into());
    // The shorter edge can be a fraction of a millimetre. Neither axis can
    // force the other to a lower DPI when both dimensions scale together.
    for n in [1, 2, 3, 100] {
        assert_eq!(
            compute_effective_dpi(600, n, 50.8, f64::from(n) * 25.4 / 300.0),
            300.0
        );
    }
    for (w, h) in [(502, 500), (503, 500), (34, 34), (2400, 1), (24, 925)] {
        let asset = Asset::new("image/png", common::make_png(w, h));
        for rotation in [ImageRotation::Deg0, ImageRotation::Deg90] {
            for (placement, plate_fit) in [
                (ImagePlacement::Inline, PageArtworkFit::Margins),
                (ImagePlacement::FullPagePlate, PageArtworkFit::Contain),
                (ImagePlacement::FullPagePlate, PageArtworkFit::Cover),
            ] {
                let spec = ImageSpec {
                    cap_to_natural_size: false,
                    rotation,
                    placement,
                    plate_fit,
                    ..Default::default()
                };
                let base = inspect_image(&id, &asset, &spec, &layout).limits.unwrap();
                for (width_percent, zoom) in [(5., 1.), (55., 1.), (100., 1.65), (20., 3.)] {
                    let draft = ImageSpec {
                        width_percent,
                        zoom,
                        ..spec.clone()
                    };
                    let measured = inspect_image(&id, &asset, &draft, &layout);
                    for mark in &base.dpi_marks {
                        let estimate = if let Some(tick) = mark.width_pct {
                            let printed = width_percent.min(base.width_pct_page_height.unwrap());
                            mark.dpi * tick / printed / zoom
                        } else {
                            mark.dpi * mark.zoom.unwrap() / zoom
                        };
                        let dpi = (estimate * 10.).round() / 10.;
                        assert_eq!(Some(dpi), measured.effective_dpi, "{w}x{h} {draft:?}");
                        assert_eq!(classify_dpi(dpi), measured.severity);
                    }
                }
            }
        }
    }
}

#[test]
fn printed_hairlines_keep_their_area_in_inline_and_rotated_frames() {
    use quire_core::model::ImageRotation;

    for (w, h, rotation) in [
        (1200, 1, ImageRotation::Deg0),
        (16000, 1, ImageRotation::Deg180),
        (1, 16000, ImageRotation::Deg90),
    ] {
        let mut assets = AssetStore::default();
        let id = AssetId("rule".into());
        assets.insert(&id.0, "image/png", common::make_png(w, h));
        let work = Work {
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Rules".into(),
                blocks: vec![Block::Image {
                    asset_id: id.clone(),
                    alt: "Rule".into(),
                    caption: Some("Hairline".into()),
                }],
                children: vec![],
            }],
            assets,
            ..Default::default()
        };
        let Some(mut session) = common::make_session(work, true) else {
            return;
        };
        session
            .configure_image(
                id,
                ImageSpecPatch {
                    width_percent: Some(5.0),
                    rotation: Some(rotation),
                    ..Default::default()
                },
            )
            .unwrap();
        session.compile_and_inspect(1).unwrap();
        let pdf = lopdf::Document::load_mem(session.compiled_pdf(1).unwrap()).unwrap();
        let printed = pdf.get_pages().into_values().any(|page| {
            let images = pdf.get_page_images(page).unwrap();
            images
                .iter()
                .any(|image| (image.width, image.height) == (i64::from(w), i64::from(h)))
                && lopdf::content::Content::decode(&pdf.get_page_content(page))
                    .unwrap()
                    .operations
                    .iter()
                    .any(|op| op.operator == "Do")
        });
        assert!(printed, "omitted the {w}x{h} rule with {rotation:?}");
    }
}

#[test]
fn images_small_dpi_cap_plate_suppression_caption_pairing_and_grayscale() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let small_logo_png = common::make_png(75, 75);
    let plate_png = common::make_png(1200, 1600);
    let mut assets = AssetStore::default();
    assets.insert("logo", "image/png", small_logo_png.clone());
    assets.insert("plate", "image/png", plate_png);

    // Natural-size DPI cap prevents a 75px inline icon from blowing up to 19 DPI.
    let layout = LayoutSpec::default();
    let body_w_mm = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
    let default_spec = ImageSpec::default();
    assert!(default_spec.cap_to_natural_size);
    let capped_w_mm = effective_inline_width_mm(Some(75), body_w_mm, &default_spec);
    assert!(
        capped_w_mm <= 13.5,
        "75px logo at >=150 DPI must cap around ~12.7 mm, got {capped_w_mm:.2} mm"
    );

    // Partial patch merge: setting grayscale=true preserves existing width_percent, and
    // setting width_percent leaves cap_to_natural_size alone.
    let mut merged = ImageSpec::default();
    merged.apply_patch(ImageSpecPatch {
        grayscale: Some(true),
        contrast: Some(1.2),
        ..Default::default()
    });
    assert!(merged.grayscale);
    assert!(merged.cap_to_natural_size);
    merged.apply_patch(ImageSpecPatch {
        width_percent: Some(85.0),
        ..Default::default()
    });
    assert!(merged.cap_to_natural_size);

    let logo_asset = Asset::new("image/png", small_logo_png);
    let diag = inspect_image(&AssetId("logo".into()), &logo_asset, &merged, &layout);
    assert_eq!(diag.effective_dpi, Some(150.0));
    assert_eq!(diag.severity, DpiSeverity::Low);
    merged.apply_patch(ImageSpecPatch {
        cap_to_natural_size: Some(false),
        ..Default::default()
    });
    let diag = inspect_image(&AssetId("logo".into()), &logo_asset, &merged, &layout);
    assert_eq!(diag.severity, DpiSeverity::Critical);
    let (mime, gray_bytes) = prepare_image_for_print(&logo_asset, &merged);
    assert_eq!(mime, "image/png");
    assert_eq!(
        image::load_from_memory(&gray_bytes).unwrap().color(),
        image::ColorType::L8
    );

    // Transparent RGBA PNG converted to grayscale MUST composite over white paper (255), NOT black (0).
    let rgba_asset = Asset::new("image/png", common::make_rgba_png(16, 16));
    let (_, rgba_gray_bytes) = prepare_image_for_print(
        &rgba_asset,
        &ImageSpec {
            grayscale: true,
            ..Default::default()
        },
    );
    let rgba_gray = image::load_from_memory(&rgba_gray_bytes)
        .unwrap()
        .to_luma8();
    assert_eq!(
        rgba_gray.get_pixel(0, 0).0[0],
        255,
        "transparent corner must composite onto white paper, not black toner"
    );
    assert!(rgba_gray.get_pixel(8, 8).0[0] < 40);

    // 1-channel grayscale image adjusted with contrast-only keeps compact ColorType::L8.
    let gray_asset = Asset::new("image/png", common::make_gray_png(32, 32));
    let (_, levels_bytes) = prepare_image_for_print(
        &gray_asset,
        &ImageSpec {
            grayscale: false,
            contrast: 1.25,
            ..Default::default()
        },
    );
    assert_eq!(
        image::load_from_memory(&levels_bytes).unwrap().color(),
        image::ColorType::L8
    );

    // Exact 150.0 DPI image (natural-size capped) must classify as Low, never Critical ("150 DPI < 150").
    let exact_150_asset = Asset::new("image/png", common::make_png(450, 300));
    let exact_diag = inspect_image(
        &AssetId("exact150".into()),
        &exact_150_asset,
        &ImageSpec::default(),
        &layout,
    );
    assert_eq!(exact_diag.effective_dpi, Some(150.0));
    assert_eq!(exact_diag.severity, DpiSeverity::Low);
    let exact_note = exact_diag.note.as_deref().unwrap_or_default();
    assert!(
        exact_note.contains("200+ DPI recommended") && !exact_note.contains("300 DPI"),
        "DPI note must match classify_dpi's 200 DPI threshold: {exact_note}"
    );

    // Tall portrait inline image height must cap well within body height so it cannot overlap folios.
    let body_h_mm = layout.trim_height_mm - layout.margin_top_mm - layout.margin_bottom_mm;
    let (_, tall_h_mm) = effective_inline_box_mm(
        Some(800),
        Some(3200),
        body_w_mm,
        body_h_mm,
        &ImageSpec {
            cap_to_natural_size: false,
            width_percent: 100.0,
            ..Default::default()
        },
        true,
    );
    assert!(
        tall_h_mm.unwrap() <= body_h_mm * 0.75,
        "tall portrait inline image must stay capped safely above bottom folio"
    );

    // FullPagePlate suppresses running header & folio; caption avoids duplicate "Figure 1:" prefix;
    // requesting grayscale on a vector SVG emits an explicit warning.
    assets.insert(
        "diagram-svg",
        "image/svg+xml",
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40"><rect width="40" height="40" fill="red"/></svg>"#
            .to_vec(),
    );
    let work = Work {
        metadata: WorkMetadata {
            title: "Illustrated Work".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1: Plates".into(),
            blocks: vec![
                Block::Image {
                    asset_id: AssetId("logo".into()),
                    alt: "Publisher mark".into(),
                    caption: Some("Fig. 1. Publisher Emblem".into()),
                },
                Block::Image {
                    asset_id: AssetId("diagram-svg".into()),
                    alt: "SVG Diagram".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("Introductory note.".into())]),
                Block::Image {
                    asset_id: AssetId("plate".into()),
                    alt: "Full Plate".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut overrides = BTreeMap::new();
    overrides.insert(
        AssetId("plate".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    overrides.insert(
        AssetId("diagram-svg".into()),
        ImageSpec {
            grayscale: true,
            ..Default::default()
        },
    );
    let book = PhysicalBook {
        id: 1,
        title: work.metadata.title.clone(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: TocConfig {
            enabled: false,
            ..Default::default()
        },
        layout: LayoutSpec {
            include_title_page: false,
            running_headers: true,
            ..LayoutSpec::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };
    let (doc, diag, _) = compile_document_with_library(
        &work,
        &book,
        &fonts,
        &library,
        &AssetStore::default(),
        &overrides,
        &ImpositionSpec::default(),
    )
    .expect("compile illustrated book");
    assert!(
        diag.warnings
            .iter()
            .any(|w| w.contains("diagram-svg") && w.contains("ignores grayscale")),
        "expected SVG grayscale warning, got {:?}",
        diag.warnings
    );

    let p1_text: String = common::extract_frame_lines(&doc.pages()[0].frame, 0.0, 700.0)
        .into_iter()
        .map(|l| l.text)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(p1_text.contains("Fig. 1. Publisher Emblem"));
    assert!(
        !p1_text.contains("Figure 1:"),
        "must not prepend conflicting Typst 'Figure 1:' prefix: {p1_text}"
    );

    // FullPagePlate lives on the final page and must have ZERO running header / page number text!
    let plate_page = doc.pages().last().unwrap();
    let plate_text = common::extract_frame_lines(&plate_page.frame, 0.0, 700.0);
    assert!(
        plate_text.is_empty(),
        "FullPagePlate must suppress headers and folios; found text: {plate_text:?}"
    );
}

/// Keep-with-next on an inline illustration: the session accepts the image index, the image block
/// is emitted `sticky: true` (also when the flag sits on a caption paragraph the image absorbs),
/// a full-page plate ignores it, and in the laid-out book a sticky image moves to the next page
/// with the paragraph that follows it instead of being stranded at the foot of the page.
#[test]
fn image_keep_with_next_is_sticky_and_moves_with_following_paragraph() {
    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    // `filler` one-line paragraphs push the image down the page in steps of one line; the
    // paragraph after the image is a single unbreakable line, so at some offset it no longer
    // fits beneath the image.
    let build_work = |filler: usize, caption_as_paragraph: bool| -> Work {
        let mut assets = AssetStore::default();
        assets.insert("fig", "image/png", common::make_png(1200, 900));
        let mut blocks: Vec<Block> = (0..filler)
            .map(|i| Block::paragraph(vec![Inline::Text(format!("Filler line {i}."))]))
            .collect();
        if caption_as_paragraph {
            blocks.push(Block::Image {
                asset_id: AssetId("fig".into()),
                alt: "Figure".into(),
                caption: None,
            });
            blocks.push(Block::paragraph(vec![Inline::Text(
                "Fig. 7. The sewing frame.".into(),
            )]));
        } else {
            blocks.push(Block::Image {
                asset_id: AssetId("fig".into()),
                alt: "Figure".into(),
                caption: Some("Fig. 7. The sewing frame.".into()),
            });
        }
        blocks.push(Block::paragraph(vec![Inline::Text("Aftermark.".into())]));
        Work {
            metadata: WorkMetadata {
                title: "Sticky Figures".into(),
                ..Default::default()
            },
            tree: vec![LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks,
                children: Vec::new(),
            }],
            assets,
            ..Default::default()
        }
    };

    // Pages (0-based) holding the caption line and the following paragraph.
    let placement = |work: &Work, kwn: Option<Vec<usize>>| -> (usize, usize) {
        let mut layout = LayoutSpec {
            include_title_page: false,
            ..LayoutSpec::default()
        };
        if let Some(idx) = kwn {
            layout
                .keep_with_next_blocks
                .insert(NodeId(1), idx.into_iter().collect());
        }
        let book = PhysicalBook {
            id: 1,
            title: work.metadata.title.clone(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            toc: TocConfig {
                enabled: false,
                ..Default::default()
            },
            layout,
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };
        let (doc, _, _) = compile_document_with_library(
            work,
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &BTreeMap::new(),
            &ImpositionSpec::default(),
        )
        .expect("compile illustrated chapter");
        let page_of = |needle: &str| {
            doc.pages()
                .iter()
                .position(|p| {
                    common::extract_frame_lines(&p.frame, 0.0, 10_000.0)
                        .iter()
                        .any(|l| l.text.contains(needle))
                })
                .unwrap_or_else(|| panic!("{needle} not laid out"))
        };
        (page_of("sewing frame"), page_of("Aftermark"))
    };

    for caption_as_paragraph in [false, true] {
        // Find an offset where, without the flag, the image ends a page and the next paragraph
        // starts the following one.
        let filler = (1..80)
            .find(|&n| {
                let (img, next) = placement(&build_work(n, caption_as_paragraph), None);
                img != next
            })
            .expect("some filler count strands the image at a page foot");
        let work = build_work(filler, caption_as_paragraph);
        // The image is block `filler`; a flag on the caption paragraph it absorbs still counts.
        let flagged = vec![filler + usize::from(caption_as_paragraph)];
        let (img_page, next_page) = placement(&work, Some(flagged.clone()));
        assert_eq!(
            img_page, next_page,
            "keep-with-next image (flag at {flagged:?}, caption paragraph: {caption_as_paragraph}) must share a page with the next paragraph"
        );
    }

    // Session validation accepts an image index; the emitted source marks only the flagged image.
    let mut session = common::make_session(build_work(2, true), true).unwrap();
    let mut kwn = BTreeMap::new();
    kwn.insert(NodeId(1), Some(vec![2]));
    session
        .set_typography(
            1,
            TypographyPatch {
                keep_with_next_blocks: kwn,
                ..Default::default()
            },
        )
        .expect("keep_with_next accepts an image block");
    let proj = session.project().unwrap();
    let vol = proj.volume(1).unwrap();
    let nodes: Vec<&LiteraryNode> = vec![proj.work().unwrap().find_node(NodeId(1)).unwrap()];
    let mut prepared = std::collections::HashMap::new();
    prepared.insert(
        AssetId("fig".into()),
        quire_core::typeset::PreparedAsset {
            vpath: "/assets/fig.png".into(),
            width_px: Some(1200),
            height_px: Some(900),
            intrinsic_size: Some((1200.0, 900.0)),
            faded_vpaths: Default::default(),
        },
    );
    let src = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        vol,
        &nodes,
        &prepared,
        &BTreeMap::new(),
    );
    assert!(
        src.contains("#block(breakable: false, sticky: true, width: 100%, above: 3mm, below: 3mm)[#align(center)[\n  #box(height: auto)[#image(\"/assets/fig.png\""),
        "inline image with keep_with_next must emit sticky: true:\n{src}"
    );

    // The same flag on a full-page plate is ignored: the plate sits between its own page breaks.
    let mut plate_overrides = BTreeMap::new();
    plate_overrides.insert(
        AssetId("fig".into()),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            ..Default::default()
        },
    );
    let plate_src = quire_core::typeset::generate_typst_source(
        proj.work().unwrap(),
        vol,
        &nodes,
        &prepared,
        &plate_overrides,
    );
    assert!(
        plate_src.contains("<quire-plate>")
            && !plate_src.contains("#block(breakable: false, sticky: true"),
        "full-page plate must not be emitted sticky:\n{plate_src}"
    );
}

/// `caption_override`: `None` prints the source caption, a blank string hides it, any other text
/// replaces it. A paired "Fig. N" paragraph never prints next to the caption that replaced it.
#[test]
fn caption_override_replaces_or_hides_the_paired_source_caption() {
    let fig = AssetId("fig".into());
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(600, 400));
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: fig.clone(),
                    alt: "Plough".into(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text("Fig. 2. The plough.".into())]),
                Block::paragraph(vec![Inline::Text("Body text.".into())]),
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();

    let typst_src = |session: &quire_core::session::QuireSession| {
        let proj = session.project().unwrap();
        let work = proj.work().unwrap();
        let nodes = vec![work.find_node(NodeId(1)).unwrap()];
        let prepared = std::collections::HashMap::from([(
            fig.clone(),
            quire_core::typeset::PreparedAsset {
                vpath: "/assets/fig.png".into(),
                width_px: Some(600),
                height_px: Some(400),
                intrinsic_size: Some((600.0, 400.0)),
                faded_vpaths: Default::default(),
            },
        )]);
        quire_core::typeset::generate_typst_source(
            work,
            proj.volume(1).unwrap(),
            &nodes,
            &prepared,
            &proj.image_overrides,
        )
    };
    let set_override = |session: &mut quire_core::session::QuireSession, value: &str| {
        session
            .configure_image(
                fig.clone(),
                ImageSpecPatch {
                    caption_override: Some(Some(value.into())),
                    ..Default::default()
                },
            )
            .unwrap();
    };
    let image_caption = |session: &quire_core::session::QuireSession| {
        session.read_chapter(NodeId(1), 0, 10).unwrap().blocks[0]
            .caption
            .clone()
    };

    let diag = &session.inspect_images(1).unwrap()[0];
    assert_eq!(diag.source_caption.as_deref(), Some("Fig. 2. The plough."));
    assert_eq!(typst_src(&session).matches("The plough.").count(), 1);
    // The paired paragraph is listed as block 1, so the image block does not repeat it.
    assert_eq!(image_caption(&session), None);

    set_override(&mut session, "The heavy plough.");
    let src = typst_src(&session);
    assert!(src.contains("The heavy plough."), "{src}");
    assert!(
        !src.contains("Fig. 2."),
        "the replaced paired caption must not print as a paragraph:\n{src}"
    );
    assert!(src.contains("Body text."));
    assert_eq!(
        image_caption(&session).as_deref(),
        Some("The heavy plough.")
    );
    let diag = &session.inspect_images(1).unwrap()[0];
    assert_eq!(diag.source_caption.as_deref(), Some("Fig. 2. The plough."));

    set_override(&mut session, "");
    let src = typst_src(&session);
    assert!(
        !src.contains("plough") && !src.contains("#v(1.8mm)"),
        "a blank override hides the caption:\n{src}"
    );
    assert!(src.contains("Body text."));
    assert_eq!(image_caption(&session), None);
}

/// A blank `caption_override` also hides an image's own caption, and frees its height budget.
#[test]
fn blank_caption_override_hides_an_inline_source_caption() {
    let fig = AssetId("fig".into());
    let mut assets = AssetStore::default();
    assets.insert("fig", "image/png", common::make_png(400, 1200));
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Ch 1".into(),
            blocks: vec![Block::Image {
                asset_id: fig.clone(),
                alt: String::new(),
                caption: Some("Plate IV. The bindery.".into()),
            }],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();
    let captioned = session.inspect_images(1).unwrap()[0].clone();
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0]
            .caption
            .as_deref(),
        Some("Plate IV. The bindery.")
    );

    session
        .configure_image(
            fig.clone(),
            ImageSpecPatch {
                caption_override: Some(Some(" ".into())),
                width_percent: Some(100.0),
                ..Default::default()
            },
        )
        .unwrap();
    let hidden = session.inspect_images(1).unwrap()[0].clone();
    assert_eq!(
        hidden.source_caption.as_deref(),
        Some("Plate IV. The bindery.")
    );
    assert_eq!(
        session.read_chapter(NodeId(1), 0, 1).unwrap().blocks[0].caption,
        None
    );

    session
        .configure_image(
            fig,
            ImageSpecPatch {
                caption_override: Some(None),
                ..Default::default()
            },
        )
        .unwrap();
    let restored = session.inspect_images(1).unwrap()[0].clone();
    assert!(
        hidden.effective_dpi.unwrap() < restored.effective_dpi.unwrap(),
        "an uncaptioned tall image gets the larger height budget: {hidden:?} vs {restored:?}"
    );
    assert_eq!(captioned.effective_dpi, restored.effective_dpi);
}

#[test]
fn lowering_width_percent_keeps_natural_cap_and_never_lowers_dpi() {
    let layout = LayoutSpec::default();
    let body_w_mm = layout.trim_width_mm - layout.margin_inner_mm - layout.margin_outer_mm;
    let asset = Asset::new("image/png", common::make_png(450, 300));
    let id = AssetId("figure".into());
    let natural_pct = 450.0 / 150.0 * 25.4 / body_w_mm * 100.0;
    assert!(
        natural_pct < 85.0,
        "fixture must be capped at the default width"
    );

    let mut spec = ImageSpec::default();
    let start = inspect_image(&id, &asset, &spec, &layout);
    assert_eq!(start.effective_dpi, Some(150.0));
    let start_pct = start.effective_width_percent.expect("inline raster width");
    assert!(
        (start_pct - natural_pct).abs() < 0.11,
        "{start_pct} vs {natural_pct}"
    );

    let mut prev_dpi = start.effective_dpi.unwrap();
    for pct in (5..=100).rev().step_by(5).map(f64::from) {
        spec.apply_patch(ImageSpecPatch {
            width_percent: Some(pct),
            ..Default::default()
        });
        assert!(
            spec.cap_to_natural_size,
            "width_percent {pct} cleared the cap"
        );
        let diag = inspect_image(&id, &asset, &spec, &layout);
        let dpi = diag.effective_dpi.unwrap();
        assert!(
            dpi >= 150.0,
            "capped image fell below 150 DPI at {pct}%: {dpi}"
        );
        if pct <= 85.0 {
            assert!(
                dpi >= prev_dpi,
                "DPI dropped from {prev_dpi} to {dpi} at {pct}%"
            );
            prev_dpi = dpi;
        }
        let eff = diag.effective_width_percent.unwrap();
        assert!(eff <= pct.min(natural_pct) + 0.11, "{eff} at {pct}%");
    }
    spec.apply_patch(ImageSpecPatch {
        width_percent: Some(40.0),
        ..Default::default()
    });
    let sharp = inspect_image(&id, &asset, &spec, &layout);
    assert!(
        sharp.effective_dpi.unwrap() > 200.0,
        "{:?}",
        sharp.effective_dpi
    );
    assert_eq!(sharp.severity, DpiSeverity::Ok);

    spec.apply_patch(ImageSpecPatch {
        width_percent: Some(100.0),
        cap_to_natural_size: Some(false),
        ..Default::default()
    });
    assert!(!spec.cap_to_natural_size);
    let uncapped = inspect_image(&id, &asset, &spec, &layout);
    assert!(uncapped.effective_dpi.unwrap() < 150.0);
    // The percent comes back through millimetres, so it can miss 100 in the last bit.
    let full = uncapped.effective_width_percent.unwrap();
    assert!((full - 100.0).abs() < 1e-9, "{full}");
}

#[test]
fn framed_image_geometry_invariants_hold_for_fit_rotation_zoom_and_offset() {
    use quire_core::images::compute_framed_geometry;
    use quire_core::model::{ImageRotation, PageArtworkFit};

    // Wide 2:1 landscape image inside A5 portrait (148 x 210 mm):
    // Cover fills 210 mm tall -> 420 mm wide; offset_x = -1..+1 stays gapless across [0, 148].
    for ox in [-1.0, 0.0, 1.0] {
        let g = compute_framed_geometry(
            1200.0,
            600.0,
            148.0,
            210.0,
            PageArtworkFit::Cover,
            ImageRotation::Deg0,
            0.5, // Cover clamps zoom < 1.0 up to 1.0 so no gaps open.
            0.25,
            ox,
            0.0,
        );
        assert!((g.vis_h_mm - 210.0).abs() < 1e-6);
        assert!((g.vis_w_mm - 420.0).abs() < 1e-6);
        assert!(g.dx_mm <= 1e-6, "cover must never leave left gap: {g:?}");
        assert!(
            g.dx_mm + g.vis_w_mm >= 148.0 - 1e-6,
            "cover must never leave right gap: {g:?}"
        );
    }

    // Rotating 90° turns 1200x600 landscape into 600x1200 portrait (1:2).
    // In Cover on 148x210, width fills 148 mm and height becomes 296 mm; pre_rot swaps back.
    let g_rot = compute_framed_geometry(
        1200.0,
        600.0,
        148.0,
        210.0,
        PageArtworkFit::Cover,
        ImageRotation::Deg90,
        1.0,
        0.25,
        0.0,
        -1.0,
    );
    assert!((g_rot.vis_w_mm - 148.0).abs() < 1e-6);
    assert!((g_rot.vis_h_mm - 296.0).abs() < 1e-6);
    assert!((g_rot.pre_rot_w_mm - 296.0).abs() < 1e-6);
    assert!((g_rot.pre_rot_h_mm - 148.0).abs() < 1e-6);
    assert!((g_rot.dy_mm - 0.0).abs() < 1e-6);

    // Contain at zoom 0.5 centers a smaller emblem cleanly inside frame; offset -1..+1 stays inside.
    let g_small = compute_framed_geometry(
        1000.0,
        1000.0,
        148.0,
        210.0,
        PageArtworkFit::Contain,
        ImageRotation::Deg0,
        0.5,
        0.25,
        1.0,
        -1.0,
    );
    assert!((g_small.vis_w_mm - 74.0).abs() < 1e-6);
    assert!((g_small.vis_h_mm - 74.0).abs() < 1e-6);
    assert!((g_small.dx_mm - 74.0).abs() < 1e-6);
    assert!((g_small.dy_mm - 0.0).abs() < 1e-6);
}

#[test]
fn illustration_rotation_alignment_plate_fit_and_zoom_compile_and_update_dpi() {
    use quire_core::model::{ImageAlignment, ImageRotation, PageArtworkFit};

    let png_wide = common::make_png(1200, 600);
    let svg_art = b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\" viewBox=\"0 0 200 100\"><rect width=\"200\" height=\"100\" fill=\"#444\"/></svg>".to_vec();

    let mut assets = AssetStore::default();
    assets.insert("wide", "image/png", png_wide);
    assets.insert("vec", "image/svg+xml", svg_art);

    let work = Work {
        metadata: WorkMetadata {
            title: "Framed Plates".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Opening text.".into())]),
                Block::Image {
                    asset_id: AssetId("wide".into()),
                    alt: "Wide map".into(),
                    caption: Some("A wide foldout map.".into()),
                },
                Block::Image {
                    asset_id: AssetId("vec".into()),
                    alt: "Vector crest".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };

    let Some(mut session) = common::make_session(work, true) else {
        return;
    };

    // Inline: rotate 90°, align left, zoom 1.5x, offset.
    let updated = session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                width_percent: Some(60.0),
                cap_to_natural_size: Some(false),
                rotation: Some(ImageRotation::Deg90),
                alignment: Some(ImageAlignment::Left),
                zoom: Some(1.5),
                offset_x: Some(-0.5),
                offset_y: Some(0.25),
                ..Default::default()
            },
        )
        .expect("configure inline framing");
    assert_eq!(updated.rotation, ImageRotation::Deg90);
    assert_eq!(updated.alignment, ImageAlignment::Left);
    assert!((updated.zoom - 1.5).abs() < 1e-6);

    let diag_inline = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap();
    let inline_dpi = diag_inline.effective_dpi.expect("raster dpi");

    // FullPagePlate Cover on wide 1200x600 (0°): stretches 600px across ~182mm -> ~84 DPI (critical).
    // Rotating 90° makes it 600x1200 portrait -> 600px across 148mm -> ~103 DPI (higher!).
    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                rotation: Some(ImageRotation::Deg0),
                zoom: Some(1.0),
                offset_x: Some(0.0),
                offset_y: Some(0.0),
                ..Default::default()
            },
        )
        .expect("plate cover deg0");
    let dpi_cover_0 = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap()
        .effective_dpi
        .unwrap();

    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                rotation: Some(ImageRotation::Deg90),
                ..Default::default()
            },
        )
        .expect("plate cover deg90");
    let dpi_cover_90 = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "wide")
        .unwrap()
        .effective_dpi
        .unwrap();
    assert!(
        dpi_cover_90 > dpi_cover_0 + 10.0,
        "rotating wide plate 90° into portrait cover should raise DPI ({dpi_cover_0} -> {dpi_cover_90}; inline was {inline_dpi})"
    );

    // SVG illustration with rotation + plate cover stays vector (effective_dpi None, Ok).
    session
        .configure_image(
            AssetId("vec".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                rotation: Some(ImageRotation::Deg270),
                zoom: Some(1.4),
                offset_x: Some(0.5),
                offset_y: Some(-0.5),
                ..Default::default()
            },
        )
        .expect("configure svg plate");
    let vec_diag = session
        .inspect_images(1)
        .unwrap()
        .into_iter()
        .find(|d| d.asset_id.0 == "vec")
        .unwrap();
    assert_eq!(vec_diag.effective_dpi, None);
    assert_eq!(vec_diag.severity, DpiSeverity::Ok);
    assert_eq!(vec_diag.rotation, ImageRotation::Deg270);

    // Real Typst compilation succeeds with zero errors for both rotated raster & SVG plates.
    let compiled = session
        .compile_and_inspect(1)
        .expect("compile framed plates");
    assert!(compiled.total_pages >= 4);

    // Inline rotated + aligned compilation also succeeds.
    session
        .configure_image(
            AssetId("wide".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::Inline),
                alignment: Some(ImageAlignment::Right),
                rotation: Some(ImageRotation::Deg180),
                zoom: Some(1.3),
                ..Default::default()
            },
        )
        .expect("switch back to inline");
    let compiled_inline = session
        .compile_and_inspect(1)
        .expect("compile framed inline");
    assert!(compiled_inline.total_pages >= 2);
}

#[test]
fn long_plate_caption_expands_band_on_small_trim_and_warns_past_cap() {
    use quire_core::model::PageArtworkFit;

    let img_bytes = common::make_png(600, 600);
    let mut assets = AssetStore::default();
    assets.insert("plate.png", "image/png", img_bytes.clone());
    let work = Work {
        metadata: WorkMetadata {
            title: "Plate Caption Test".into(),
            ..Default::default()
        },
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Opening text.".into())]),
                Block::Image {
                    asset_id: AssetId("plate.png".into()),
                    alt: "Plate".into(),
                    caption: None,
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    assert!(session.ensure_custom_asset("leaf-div", "image/png", img_bytes));

    // Leaf chapters have no divider page, so divider_page_assets rejects them consistently with divider_page_framings.
    let leaf_err = session
        .set_typography(
            1,
            TypographyPatch {
                divider_page_assets: BTreeMap::from([(
                    NodeId(1),
                    Some(AssetId("leaf-div".into())),
                )]),
                ..Default::default()
            },
        )
        .unwrap_err();
    assert!(
        leaf_err.to_string().contains("divider_page_assets[1]"),
        "expected field-named error, got {leaf_err}"
    );

    // Switch to A6 trim (105x148 mm) with 16/12/14/16 margins.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(105.0),
                trim_height_mm: Some(148.0),
                margin_inner_mm: Some(16.0),
                margin_outer_mm: Some(12.0),
                margin_top_mm: Some(14.0),
                margin_bottom_mm: Some(16.0),
                ..Default::default()
            },
        )
        .unwrap();

    let cap_500 =
        "Descriptive archival plate legend explaining provenance and woodblock craft. ".repeat(6);
    assert!(cap_500.chars().count() <= 500);
    session
        .configure_image(
            AssetId("plate.png".into()),
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                plate_fit: Some(PageArtworkFit::Cover),
                caption_override: Some(Some(cap_500.clone())),
                ..Default::default()
            },
        )
        .unwrap();
    let layout = session.get_volume_settings(1).unwrap().layout;
    let ((_, h_500), ov_500) = quire_core::images::plate_frame_mm_with_caption(
        &layout,
        PageArtworkFit::Cover,
        Some(&cap_500),
    );
    assert!(
        h_500 < 98.0 && !ov_500,
        "~460-char caption on A6 should shrink plate frame cleanly without overflow (h={h_500:.1}, ov={ov_500})"
    );
    let diag_500 = session.compile_and_inspect(1).unwrap();
    assert!(
        !diag_500
            .warnings
            .iter()
            .any(|w| w.contains("plate caption")),
        "caption fitting inside expanded band must not warn: {:?}",
        diag_500.warnings
    );

    // On a miniature trim (85x115 mm), a max-length 500-char caption hits the 55% reserve cap
    // and emits a clear compile warning instead of silently clipping.
    session
        .set_typography(
            1,
            TypographyPatch {
                trim_width_mm: Some(85.0),
                trim_height_mm: Some(115.0),
                margin_inner_mm: Some(12.0),
                margin_outer_mm: Some(10.0),
                margin_top_mm: Some(10.0),
                margin_bottom_mm: Some(14.0),
                ..Default::default()
            },
        )
        .unwrap();
    let mini_layout = session.get_volume_settings(1).unwrap().layout;
    let (_, ov_mini) = quire_core::images::plate_frame_mm_with_caption(
        &mini_layout,
        PageArtworkFit::Cover,
        Some(&cap_500),
    );
    assert!(ov_mini);
    let diag_mini = session.compile_and_inspect(1).unwrap();
    assert!(
        diag_mini
            .warnings
            .iter()
            .any(|w| w.contains("plate caption") && w.contains("plate.png")),
        "overflowing miniature-trim caption must emit plate caption warning: {:?}",
        diag_mini.warnings
    );
}

#[test]
fn hidden_images_and_blockquotes_pair_and_hide_fig_captions_consistently() {
    let fig_top = AssetId("fig-top.png".into());
    let fig_bq = AssetId("fig-bq.png".into());
    let mut assets = AssetStore::default();
    assets.insert("fig-top.png", "image/png", common::make_png(200, 150));
    assets.insert("fig-bq.png", "image/png", common::make_png(200, 150));

    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::Image {
                    asset_id: fig_top.clone(),
                    alt: String::new(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text(
                    "Fig. 1. Top-level paired caption.".into(),
                )]),
                Block::BlockQuote(vec![
                    Block::Image {
                        asset_id: fig_bq.clone(),
                        alt: String::new(),
                        caption: None,
                    },
                    Block::paragraph(vec![Inline::Text(
                        "Fig. 2. Blockquote paired caption.".into(),
                    )]),
                ]),
                Block::paragraph(vec![Inline::Text("Ordinary body text.".into())]),
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let mut session = common::make_session(work, false).unwrap();

    // 1. Hiding fig_top omits the image itself while leaving a heuristically paired prose
    //    paragraph ("Fig. 1.") untouched; overriding visible fig_bq inside Block::BlockQuote
    //    replaces its paired "Fig. 2." caption without duplicating it.
    session
        .configure_image(
            fig_top.clone(),
            ImageSpecPatch {
                placement: Some(ImagePlacement::Hidden),
                ..Default::default()
            },
        )
        .unwrap();
    session
        .configure_image(
            fig_bq.clone(),
            ImageSpecPatch {
                caption_override: Some(Some("Custom blockquote caption.".into())),
                ..Default::default()
            },
        )
        .unwrap();

    let project = session.project().unwrap();
    let book = &project.volumes[0];
    let work_ref = project.work().unwrap();
    let nodes: Vec<_> = work_ref.reading_order_nodes();
    let mut prepared = std::collections::HashMap::new();
    for id in [&fig_top, &fig_bq] {
        prepared.insert(
            id.clone(),
            quire_core::typeset::PreparedAsset {
                vpath: format!("/assets/{}", id.0),
                width_px: Some(200),
                height_px: Some(150),
                intrinsic_size: Some((200.0, 150.0)),
                faded_vpaths: Default::default(),
            },
        );
    }
    let src = quire_core::typeset::generate_typst_source(
        work_ref,
        book,
        &nodes,
        &prepared,
        &project.image_overrides,
    );
    assert!(
        !src.contains("/assets/fig-top.png"),
        "hiding an image must omit the image from Typst source:\n{src}"
    );
    assert!(
        src.contains("Fig. 1. Top-level paired caption."),
        "hiding an image must leave a heuristically paired paragraph untouched:\n{src}"
    );
    assert!(
        !src.contains("Fig. 2. Blockquote paired caption."),
        "blockquote image caption_override must consume its paired Fig. N caption:\n{src}"
    );
    assert!(
        src.contains("Custom blockquote caption."),
        "blockquote image caption_override must print:\n{src}"
    );
    assert!(src.contains("Ordinary body text."));

    // 2. Hiding the blockquote image suppresses both the image and its caption_override while
    //    restoring the underlying prose paragraph ("Fig. 2.") untouched.
    session
        .configure_image(
            fig_bq.clone(),
            ImageSpecPatch {
                placement: Some(ImagePlacement::Hidden),
                ..Default::default()
            },
        )
        .unwrap();
    let project = session.project().unwrap();
    let src_hidden = quire_core::typeset::generate_typst_source(
        project.work().unwrap(),
        &project.volumes[0],
        &project.work().unwrap().reading_order_nodes(),
        &prepared,
        &project.image_overrides,
    );
    assert!(
        !src_hidden.contains("/assets/fig-bq.png")
            && !src_hidden.contains("Custom blockquote caption.")
            && src_hidden.contains("Fig. 2. Blockquote paired caption."),
        "hiding blockquote image must suppress image and override while leaving paired prose untouched:\n{src_hidden}"
    );

    // 3. High regression guard: setting `full_page_plate` on an image inside `Block::BlockQuote`
    //    must close `#pad[...]` around the plate so Typst compiles without container-pagebreak error.
    let plate_work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Chapter 1".into(),
            blocks: vec![
                Block::BlockQuote(vec![
                    Block::paragraph(vec![Inline::Text("Quoted lead.".into())]),
                    Block::Image {
                        asset_id: fig_bq.clone(),
                        alt: String::new(),
                        caption: None,
                    },
                    Block::paragraph(vec![Inline::Text("Fig. 2. Plate in quote.".into())]),
                    Block::paragraph(vec![Inline::Text("Quoted tail.".into())]),
                ]),
                Block::Image {
                    asset_id: fig_top.clone(),
                    alt: String::new(),
                    caption: None,
                },
                Block::paragraph(vec![Inline::Text(
                    "Plate armour was already obsolete by the seventeenth century.".into(),
                )]),
            ],
            children: Vec::new(),
        }],
        assets: session.project().unwrap().work().unwrap().assets.clone(),
        ..Default::default()
    };
    let Some(mut plate_sess) = common::make_session(plate_work, true) else {
        return;
    };
    plate_sess
        .configure_image(
            fig_bq,
            ImageSpecPatch {
                placement: Some(ImagePlacement::FullPagePlate),
                ..Default::default()
            },
        )
        .unwrap();
    plate_sess
        .configure_image(
            fig_top,
            ImageSpecPatch {
                placement: Some(ImagePlacement::Hidden),
                ..Default::default()
            },
        )
        .unwrap();
    let diag = plate_sess
        .compile_and_inspect(1)
        .expect("full_page_plate inside Block::BlockQuote must compile cleanly");
    assert!(diag.total_pages >= 2);
    let plate_src = quire_core::typeset::generate_typst_source(
        plate_sess.project().unwrap().work().unwrap(),
        &plate_sess.project().unwrap().volumes[0],
        &plate_sess
            .project()
            .unwrap()
            .work()
            .unwrap()
            .reading_order_nodes(),
        &prepared,
        &plate_sess.project().unwrap().image_overrides,
    );
    assert!(
        plate_src.contains("Plate armour was already obsolete"),
        "ordinary prose starting with 'Plate ' must never be deleted when preceding image is hidden"
    );
}

#[test]
fn inspect_images_preserves_other_volume_source_captions_while_preferring_active_volume() {
    let mut assets = AssetStore::default();
    let fig_v1 = assets.insert("v1.png", "image/png", common::make_png(600, 400));
    let fig_v2 = assets.insert("v2.png", "image/png", common::make_png(600, 400));
    let fig_shared = assets.insert("shared.png", "image/png", common::make_png(600, 400));
    let fig_uncaptioned_v1 = assets.insert("plain_v1.png", "image/png", common::make_png(600, 400));

    let work = Work {
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Vol 1 Ch 1".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: fig_v1.clone(),
                        alt: String::new(),
                        caption: Some("Volume 1 plate".into()),
                    },
                    Block::Image {
                        asset_id: fig_shared.clone(),
                        alt: String::new(),
                        caption: Some("Shared caption in Vol 1".into()),
                    },
                    Block::Image {
                        asset_id: fig_uncaptioned_v1.clone(),
                        alt: String::new(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Vol 2 Ch 1".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: fig_v2.clone(),
                        alt: String::new(),
                        caption: Some("Volume 2 plate".into()),
                    },
                    Block::Image {
                        asset_id: fig_shared.clone(),
                        alt: String::new(),
                        caption: Some("Shared caption in Vol 2".into()),
                    },
                    Block::Image {
                        asset_id: fig_uncaptioned_v1.clone(),
                        alt: String::new(),
                        caption: Some("Only captioned in Vol 2".into()),
                    },
                ],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };

    let mut session = common::make_session(work, false).unwrap();
    session
        .set_physical_splits(vec![
            quire_core::structure::PhysicalSplitSpec {
                title: "Volume I".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(1)],
                include_toc: None,
                toc: None,
            },
            quire_core::structure::PhysicalSplitSpec {
                title: "Volume II".into(),
                subtitle: None,
                author_line: None,
                node_ids: vec![NodeId(2)],
                include_toc: None,
                toc: None,
            },
        ])
        .unwrap();

    let v1_imgs = session.inspect_images(1).unwrap();
    let cap_of = |id: &AssetId| {
        v1_imgs
            .iter()
            .find(|d| &d.asset_id == id)
            .and_then(|d| d.source_caption.as_deref())
    };
    assert_eq!(cap_of(&fig_v1), Some("Volume 1 plate"));
    assert_eq!(
        cap_of(&fig_v2),
        Some("Volume 2 plate"),
        "Volume 2 illustration must keep its source caption when inspecting Volume 1"
    );
    assert_eq!(
        cap_of(&fig_shared),
        Some("Shared caption in Vol 1"),
        "active volume caption must take precedence for shared assets"
    );
    assert_eq!(
        cap_of(&fig_uncaptioned_v1),
        None,
        "an image used uncaptioned in the active volume must not borrow another volume's caption"
    );

    // `replace_book_asset_for_volume` (via `inspect_single_book_asset`) must obey the same rule.
    let replaced_v2 = session
        .replace_book_asset_for_volume(&fig_v2, "image/png", common::make_png(600, 400), Some(1))
        .unwrap();
    assert_eq!(
        replaced_v2.source_caption.as_deref(),
        Some("Volume 2 plate"),
        "single-asset inspection from Volume 1 must still keep Volume 2's source caption"
    );
    let replaced_uncaptioned = session
        .replace_book_asset_for_volume(
            &fig_uncaptioned_v1,
            "image/png",
            common::make_png(600, 400),
            Some(1),
        )
        .unwrap();
    assert_eq!(replaced_uncaptioned.source_caption, None);
    let replaced_v2_shared = session
        .replace_book_asset_for_volume(
            &fig_shared,
            "image/png",
            common::make_png(600, 400),
            Some(2),
        )
        .unwrap();
    assert_eq!(
        replaced_v2_shared.source_caption.as_deref(),
        Some("Shared caption in Vol 2")
    );
}

#[test]
fn chapter_ending_full_page_plate_suppresses_blank_verso_header_and_folio() {
    use quire_core::model::{ChapterStart, PageArtworkFit, PageNumberPosition};

    let Some(fonts) = common::load_test_font() else {
        return;
    };
    let library = new_library();

    let mut assets = AssetStore::default();
    let plate_id = assets.insert("end-plate.png", "image/png", common::make_png(800, 1200));

    // Enough prose in Chapter 1 to span 2 pages (p. 1 recto, p. 2 verso), so the trailing
    // FullPagePlate lands on p. 3 (odd/recto). Under ChapterStart::Recto, Chapter 2 must open
    // on p. 5 (recto), making p. 4 an inserted blank verso right after the chapter-ending plate.
    let filler = "The craft of bookbinding pairs durable sewn signatures with balanced page margins and quiet typographic rhythm. ".repeat(14);
    let mut ch1_blocks: Vec<Block> = (0..10)
        .map(|_| Block::paragraph(vec![Inline::Text(filler.clone())]))
        .collect();
    ch1_blocks.push(Block::Image {
        asset_id: plate_id.clone(),
        alt: "Closing plate".into(),
        caption: None,
    });

    let work = Work {
        metadata: WorkMetadata {
            title: "Plate Verso Test".into(),
            authors: vec!["Binder".into()],
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter One".into(),
                blocks: ch1_blocks,
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter Two".into(),
                blocks: vec![Block::paragraph(vec![Inline::Text(
                    "Opening paragraph of Chapter Two.".into(),
                )])],
                children: Vec::new(),
            },
        ],
        assets,
        ..Default::default()
    };

    for plate_fit in [PageArtworkFit::Margins, PageArtworkFit::Cover] {
        let mut overrides = BTreeMap::new();
        overrides.insert(
            plate_id.clone(),
            ImageSpec {
                placement: ImagePlacement::FullPagePlate,
                plate_fit,
                ..Default::default()
            },
        );

        let book = PhysicalBook {
            id: 1,
            title: "Plate Verso Test".into(),
            subtitle: None,
            subtitle_pattern: None,
            author_line: Some("Binder".into()),
            node_ids: vec![NodeId(1), NodeId(2)],
            toc: Default::default(),
            layout: LayoutSpec {
                include_title_page: false,
                include_end_page: false,
                chapter_start: ChapterStart::Recto,
                running_headers: true,
                page_number_position: PageNumberPosition::BottomCenter,
                ..Default::default()
            },
            imposition: ImpositionSpec::default(),
            paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
        };

        let (doc, diag, _) = compile_document_with_library(
            &work,
            &book,
            &fonts,
            &library,
            &AssetStore::default(),
            &overrides,
            &ImpositionSpec::default(),
        )
        .expect("compile recto book ending chapter 1 on plate");

        let ch1 = &diag.chapters[0];
        let ch2 = &diag.chapters[1];
        assert_eq!(
            ch1.end_page % 2,
            1,
            "test setup expects ch1 plate to land on an odd recto page (got ch1={ch1:?})"
        );
        let blank_verso = ch1.end_page + 1;
        assert_eq!(
            ch2.start_page,
            blank_verso + 1,
            "Chapter 2 must start on the recto after the blank verso ({plate_fit:?}): ch1={ch1:?}, ch2={ch2:?}"
        );
        assert!(
            diag.blank_verso_pages.contains(&blank_verso),
            "blank_verso_pages must record page {blank_verso} ({plate_fit:?}): {:?}",
            diag.blank_verso_pages
        );
        let blank_lines =
            common::extract_frame_lines(&doc.pages()[blank_verso - 1].frame, 0.0, 10_000.0);
        assert!(
            blank_lines.is_empty(),
            "blank verso after chapter-ending FullPagePlate ({plate_fit:?}) must suppress running header and folio; got: {blank_lines:?}"
        );
        let ch2_text: String =
            common::extract_frame_lines(&doc.pages()[ch2.start_page - 1].frame, 0.0, 10_000.0)
                .into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join(" ");
        assert!(
            ch2_text.contains("Opening paragraph of Chapter Two."),
            "Chapter 2 text missing on page {}: {ch2_text:?}",
            ch2.start_page
        );

        // SamePage after a chapter-ending plate must still start Chapter 2 on a fresh page
        // without colliding onto the plate page.
        let mut same_page_book = book.clone();
        same_page_book.layout.chapter_start = ChapterStart::SamePage;
        let (same_doc, same_diag, _) = compile_document_with_library(
            &work,
            &same_page_book,
            &fonts,
            &library,
            &AssetStore::default(),
            &overrides,
            &ImpositionSpec::default(),
        )
        .expect("compile same_page book after plate");
        assert_eq!(
            same_diag.chapters[1].start_page,
            same_diag.chapters[0].end_page + 1,
            "SamePage chapter following a chapter-ending plate must open on the next page ({plate_fit:?})"
        );
        let plate_lines = common::extract_frame_lines(
            &same_doc.pages()[same_diag.chapters[0].end_page - 1].frame,
            0.0,
            10_000.0,
        );
        assert!(
            plate_lines.is_empty(),
            "chapter-ending plate page must remain text-free under SamePage ({plate_fit:?}): {plate_lines:?}"
        );

        // Final chapter ending on a plate (no End Page) must NOT emit a spurious trailing blank page.
        let mut single_ch_book = book.clone();
        single_ch_book.node_ids = vec![NodeId(1)];
        let (single_doc, single_diag, _) = compile_document_with_library(
            &work,
            &single_ch_book,
            &fonts,
            &library,
            &AssetStore::default(),
            &overrides,
            &ImpositionSpec::default(),
        )
        .expect("compile single-chapter book ending on plate");
        assert_eq!(
            single_doc.pages().len(),
            single_diag.chapters[0].end_page,
            "book ending on a FullPagePlate must not add a trailing blank page ({plate_fit:?})"
        );
    }

    // Chapter ending with `[FullPagePlate, Paragraph([]), Paragraph([ZWSP/bidi, LineBreak])]`
    // (empty and invisible-only trailing paragraphs) must still suppress running header and folio
    // on the following blank verso and record it in `blank_verso_pages`.
    let mut empty_trailer_work = work.clone();
    empty_trailer_work.tree[0]
        .blocks
        .push(Block::paragraph(Vec::new()));
    empty_trailer_work.tree[0]
        .blocks
        .push(Block::paragraph(vec![
            Inline::Text("\u{00AD}\u{034F}\u{061C}\u{200B}\u{200C}\u{200D}\u{200F}\u{FEFF}".into()),
            Inline::LineBreak,
        ]));
    let mut trailer_overrides = BTreeMap::new();
    trailer_overrides.insert(
        plate_id.clone(),
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            plate_fit: PageArtworkFit::Margins,
            ..Default::default()
        },
    );
    let trailer_book = PhysicalBook {
        id: 1,
        title: "Plate Empty Trailer".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: Some("Binder".into()),
        node_ids: vec![NodeId(1), NodeId(2)],
        toc: Default::default(),
        layout: LayoutSpec {
            include_title_page: false,
            include_end_page: false,
            chapter_start: ChapterStart::Recto,
            running_headers: true,
            page_number_position: PageNumberPosition::BottomCenter,
            ..Default::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };
    let (trailer_doc, trailer_diag, _) = compile_document_with_library(
        &empty_trailer_work,
        &trailer_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &trailer_overrides,
        &ImpositionSpec::default(),
    )
    .expect("compile plate followed by empty paragraph");
    let trailer_blank = trailer_diag.chapters[0].end_page + 1;
    assert!(
        trailer_diag.blank_verso_pages.contains(&trailer_blank),
        "empty trailing paragraph after FullPagePlate must not drop blank_verso_pages: {:?}",
        trailer_diag.blank_verso_pages
    );
    assert!(
        common::extract_frame_lines(&trailer_doc.pages()[trailer_blank - 1].frame, 0.0, 10_000.0)
            .is_empty(),
        "empty trailing paragraph after FullPagePlate must not re-enable blank verso header/folio"
    );

    // Mid-chapter FullPagePlate followed by more prose in the SAME chapter must still break
    // cleanly onto a fresh page for the following paragraph.
    let mut mid_work = work.clone();
    mid_work.tree.truncate(1);
    mid_work.tree[0]
        .blocks
        .push(Block::paragraph(vec![Inline::Text(
            "Paragraph after mid-chapter plate.".into(),
        )]));
    let mut mid_overrides = BTreeMap::new();
    mid_overrides.insert(
        plate_id,
        ImageSpec {
            placement: ImagePlacement::FullPagePlate,
            plate_fit: PageArtworkFit::Margins,
            ..Default::default()
        },
    );
    let mid_book = PhysicalBook {
        id: 1,
        title: "Mid Plate Test".into(),
        subtitle: None,
        subtitle_pattern: None,
        author_line: None,
        node_ids: vec![NodeId(1)],
        toc: Default::default(),
        layout: LayoutSpec {
            include_title_page: false,
            include_end_page: false,
            ..Default::default()
        },
        imposition: ImpositionSpec::default(),
        paper_caliper_mm: DEFAULT_PAPER_CALIPER_MM,
    };
    let (mid_doc, mid_diag, _) = compile_document_with_library(
        &mid_work,
        &mid_book,
        &fonts,
        &library,
        &AssetStore::default(),
        &mid_overrides,
        &ImpositionSpec::default(),
    )
    .expect("compile mid-chapter plate");
    let total = mid_doc.pages().len();
    assert!(total >= 3, "expected at least 3 pages, got {total}");
    let plate_page_lines =
        common::extract_frame_lines(&mid_doc.pages()[total - 2].frame, 0.0, 10_000.0);
    assert!(
        plate_page_lines.is_empty(),
        "mid-chapter plate must remain on its own page: {plate_page_lines:?}"
    );
    let after_plate_text: String =
        common::extract_frame_lines(&mid_doc.pages()[total - 1].frame, 0.0, 10_000.0)
            .into_iter()
            .map(|l| l.text)
            .collect::<Vec<_>>()
            .join(" ");
    assert!(
        after_plate_text.contains("Paragraph after mid-chapter plate."),
        "paragraph following mid-chapter plate must land on the page after the plate (diag={:?}): {after_plate_text:?}",
        mid_diag.chapters
    );
}

#[test]
fn occurrence_caption_override_preserves_other_figures_across_typst_and_exports() {
    let mut assets = AssetStore::default();
    let red = assets.insert("red.png", "image/png", common::make_png(600, 400));

    let work = Work {
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::Paragraph {
                        content: vec![Inline::Text("Opening paragraph.".into())],
                        align: None,
                    },
                    Block::Image {
                        asset_id: red.clone(),
                        alt: "red".into(),
                        caption: Some("Plate 1: the red folio".into()),
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![
                    Block::Paragraph {
                        content: vec![Inline::Text("Later chapter.".into())],
                        align: None,
                    },
                    Block::Image {
                        asset_id: red.clone(),
                        alt: "red".into(),
                        caption: Some("Plate 4: red again".into()),
                    },
                ],
                children: Vec::new(),
            },
        ],
        assets,
        ..Work::default()
    };

    let mut sess = common::make_session(work, false).unwrap();

    let imgs_before = sess.inspect_images(1).expect("inspect_images");
    let red_before = imgs_before
        .iter()
        .find(|d| d.asset_id == red)
        .expect("red diagnostic");
    assert_eq!(red_before.occurrences.len(), 2);
    assert_eq!(red_before.occurrences[0].occurrence_key, "1:1");
    assert_eq!(
        red_before.occurrences[0].effective_caption.as_deref(),
        Some("Plate 1: the red folio")
    );
    assert_eq!(red_before.occurrences[1].occurrence_key, "2:1");
    assert_eq!(
        red_before.occurrences[1].effective_caption.as_deref(),
        Some("Plate 4: red again")
    );

    let mut map = BTreeMap::new();
    map.insert(
        "1:1".to_string(),
        Some("Plate 1: the red folio, restored".to_string()),
    );
    sess.configure_image(
        red.clone(),
        ImageSpecPatch {
            occurrence_caption_overrides: Some(Some(map)),
            ..Default::default()
        },
    )
    .expect("configure occurrence override");

    // 1. Typst source has restored Plate 1 and untouched Plate 4.
    let proj = sess.project().unwrap();
    let work_ref = proj.work().unwrap();
    let nodes = work_ref.reading_order_nodes();
    let mut prepared = std::collections::HashMap::new();
    prepared.insert(
        red.clone(),
        quire_core::typeset::PreparedAsset {
            vpath: format!("/assets/{}", red.0),
            width_px: Some(600),
            height_px: Some(400),
            intrinsic_size: Some((600.0, 400.0)),
            faded_vpaths: Default::default(),
        },
    );
    let typst_src = quire_core::typeset::generate_typst_source(
        work_ref,
        &proj.volumes[0],
        &nodes,
        &prepared,
        &proj.image_overrides,
    );
    assert_eq!(
        typst_src
            .matches("Plate 1: the red folio, restored")
            .count(),
        1
    );
    assert_eq!(typst_src.matches("Plate 4: red again").count(), 1);

    // 2. read_chapter reflects each figure's own caption.
    let ch1 = sess.read_chapter(NodeId(1), 0, 10).unwrap();
    let ch2 = sess.read_chapter(NodeId(2), 0, 10).unwrap();
    assert_eq!(
        ch1.blocks[1].caption.as_deref(),
        Some("Plate 1: the red folio, restored")
    );
    assert_eq!(ch2.blocks[1].caption.as_deref(), Some("Plate 4: red again"));

    // 3. Markdown, EPUB, and DOCX exports all preserve both distinct captions.
    for format in [
        quire_core::export::ExportManuscriptFormat::Markdown,
        quire_core::export::ExportManuscriptFormat::Epub,
        quire_core::export::ExportManuscriptFormat::Docx,
    ] {
        let exported = sess
            .export_manuscript(&quire_core::export::ExportManuscriptArgs::new(format))
            .expect("export manuscript");
        let text = if format == quire_core::export::ExportManuscriptFormat::Markdown {
            String::from_utf8(exported.bytes.clone()).unwrap_or_else(|_| {
                let mut z = zip::ZipArchive::new(std::io::Cursor::new(&exported.bytes)).unwrap();
                let mut out = String::new();
                for i in 0..z.len() {
                    let mut f = z.by_index(i).unwrap();
                    if f.name().unwrap().ends_with(".md") {
                        std::io::Read::read_to_string(&mut f, &mut out).unwrap();
                    }
                }
                out
            })
        } else {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(&exported.bytes)).unwrap();
            let mut out = String::new();
            for i in 0..z.len() {
                let mut f = z.by_index(i).unwrap();
                let name = f.name().unwrap();
                if name.ends_with(".xhtml") || name.ends_with(".xml") {
                    let mut part = String::new();
                    let _ = std::io::Read::read_to_string(&mut f, &mut part);
                    out.push_str(&part);
                }
            }
            out
        };
        assert!(
            text.contains("Plate 1: the red folio, restored"),
            "{format:?} missing overridden Plate 1 caption"
        );
        assert!(
            text.contains("Plate 4: red again"),
            "{format:?} clobbered Plate 4 caption"
        );
    }

    // 4. Deleting block 0 in Chapter 1 shifts "1:1" -> "1:0" cleanly.
    sess.delete_blocks(NodeId(1), &[0]).expect("delete block 0");
    let ch1_after_del = sess.read_chapter(NodeId(1), 0, 10).unwrap();
    assert_eq!(
        ch1_after_del.blocks[0].caption.as_deref(),
        Some("Plate 1: the red folio, restored")
    );
}

#[test]
fn occurrence_caption_overrides_bounds_anchoring_pruning_and_explicit_clear() {
    use quire_core::archive::{export_project_archive, import_project_archive};
    use quire_core::model::{
        AssetId, Block, ImageSpec, ImageSpecPatch, Inline, LiteraryNode,
        MAX_OCCURRENCE_CAPTION_OVERRIDES, NodeId, NodeKind, Project, Work, WorkMetadata,
    };

    assert_eq!(*ImageSpec::default_ref(), ImageSpec::default());

    // Block index is parsed as u32 for wasm32/native parity.
    assert!(ImageSpec::parse_occurrence_key("1:4294967295").is_some());
    assert!(ImageSpec::parse_occurrence_key("1:4294967296").is_none());

    // >256 keys are rejected by ImageSpec::validate(), apply_patch, and Project::validate().
    let mut oversized_spec = ImageSpec::default();
    let mut oversized_patch_map = BTreeMap::new();
    for i in 0..=MAX_OCCURRENCE_CAPTION_OVERRIDES {
        oversized_patch_map.insert(format!("1:{i}"), Some(format!("Cap {i}")));
    }
    oversized_spec.apply_patch(ImageSpecPatch {
        occurrence_caption_overrides: Some(Some(oversized_patch_map)),
        ..Default::default()
    });
    assert!(
        oversized_spec.occurrence_caption_overrides.len() <= MAX_OCCURRENCE_CAPTION_OVERRIDES + 1
    );
    let err = oversized_spec
        .validate()
        .expect_err(">256 occurrence overrides must be rejected");
    assert!(err.to_string().contains("256"), "unexpected error: {err}");

    // Build a 2-chapter work with two assets so anchoring can verify missing node, paragraph block,
    // and wrong asset_id rejections.
    let img_a = AssetId("img-a.png".into());
    let img_b = AssetId("img-b.png".into());
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Anchoring Test".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Chapter 1".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Intro paragraph.".into())]),
                    Block::Image {
                        asset_id: img_a.clone(),
                        alt: "A".into(),
                        caption: Some("Source A1".into()),
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Chapter 2".into(),
                blocks: vec![
                    Block::Image {
                        asset_id: img_a.clone(),
                        alt: "A2".into(),
                        caption: Some("Source A2".into()),
                    },
                    Block::Image {
                        asset_id: img_b.clone(),
                        alt: "B".into(),
                        caption: Some("Source B".into()),
                    },
                ],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    work.assets
        .insert(img_a.0.clone(), "image/png", common::make_png(300, 300));
    work.assets
        .insert(img_b.0.clone(), "image/png", common::make_png(300, 300));

    let mut sess = common::make_session(work.clone(), false).unwrap();

    // Rejects non-existent node:block key.
    let mut bad_node = BTreeMap::new();
    bad_node.insert("99:0".to_string(), Some("Ghost".to_string()));
    assert!(
        sess.configure_image(
            img_a.clone(),
            ImageSpecPatch {
                occurrence_caption_overrides: Some(Some(bad_node)),
                ..Default::default()
            }
        )
        .is_err()
    );

    // Rejects key pointing to a Paragraph instead of a Block::Image.
    let mut bad_para = BTreeMap::new();
    bad_para.insert("1:0".to_string(), Some("Not an image".to_string()));
    assert!(
        sess.configure_image(
            img_a.clone(),
            ImageSpecPatch {
                occurrence_caption_overrides: Some(Some(bad_para)),
                ..Default::default()
            }
        )
        .is_err()
    );

    // Rejects key pointing to a Block::Image belonging to a DIFFERENT asset.
    let mut bad_asset = BTreeMap::new();
    bad_asset.insert("2:1".to_string(), Some("Wrong asset".to_string()));
    assert!(
        sess.configure_image(
            img_a.clone(),
            ImageSpecPatch {
                occurrence_caption_overrides: Some(Some(bad_asset)),
                ..Default::default()
            }
        )
        .is_err()
    );

    // Accepts valid anchored key.
    let mut valid_map = BTreeMap::new();
    valid_map.insert("1:1".to_string(), Some("Custom A1".to_string()));
    sess.configure_image(
        img_a.clone(),
        ImageSpecPatch {
            occurrence_caption_overrides: Some(Some(valid_map)),
            ..Default::default()
        },
    )
    .expect("valid anchored occurrence key");

    // Explicit asset-level caption_override (without occurrence_caption_overrides) clears
    // stale occurrence overrides so it is never silently shadowed.
    let updated = sess
        .configure_image(
            img_a.clone(),
            ImageSpecPatch {
                caption_override: Some(Some("Global Override".to_string())),
                ..Default::default()
            },
        )
        .expect("explicit asset-level caption override");
    assert!(updated.occurrence_caption_overrides.is_empty());
    assert_eq!(updated.caption_override.as_deref(), Some("Global Override"));
    let ch1 = sess.read_chapter(NodeId(1), 0, 10).unwrap();
    assert_eq!(ch1.blocks[1].caption.as_deref(), Some("Global Override"));

    // Archive load prunes orphaned occurrence keys while preserving live ones, and rejects >256.
    let mut proj = Project::from_work(work);
    let mut spec = ImageSpec::default();
    spec.occurrence_caption_overrides
        .insert("1:1".to_string(), "Live A1".to_string());
    spec.occurrence_caption_overrides
        .insert("99:0".to_string(), "Orphan node".to_string());
    spec.occurrence_caption_overrides
        .insert("2:1".to_string(), "Wrong asset".to_string());
    proj.image_overrides.insert(img_a.clone(), spec);
    let zip_bytes = export_project_archive(&proj).expect("export archive");
    let imported = import_project_archive(&zip_bytes).expect("import archive");
    let pruned_map = &imported.image_overrides[&img_a].occurrence_caption_overrides;
    assert_eq!(pruned_map.len(), 1);
    assert_eq!(pruned_map.get("1:1").map(String::as_str), Some("Live A1"));

    // Oversized (>256) occurrence map in a crafted archive is rejected cleanly on import.
    let mut crafted = proj.clone();
    let crafted_spec = crafted.image_overrides.entry(img_a.clone()).or_default();
    for i in 0..=MAX_OCCURRENCE_CAPTION_OVERRIDES {
        crafted_spec
            .occurrence_caption_overrides
            .insert(format!("88:{i}"), "X".to_string());
    }
    assert!(crafted.validate().is_err());
    let bad_zip = export_project_archive(&crafted).expect("export crafted");
    assert!(
        import_project_archive(&bad_zip).is_err(),
        "archive with >256 occurrence_caption_overrides must be rejected"
    );
}

#[test]
fn inspect_images_scopes_has_caption_to_target_volume_matching_compile() {
    use quire_core::model::{
        AssetId, Block, Inline, LiteraryNode, NodeId, NodeKind, Work, WorkMetadata,
    };
    use quire_core::structure::PhysicalSplitSpec;

    let img_id = AssetId("tall-plate.png".into());
    // Tall 200x1000 image so caption height reservation changes the height-clamped effective DPI.
    let png = common::make_png(200, 1000);
    let mut work = Work {
        metadata: WorkMetadata {
            title: "Multi-Vol Image Parity".into(),
            ..Default::default()
        },
        tree: vec![
            LiteraryNode {
                id: NodeId(1),
                kind: NodeKind::Chapter,
                title: "Vol 1 Chapter".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Volume one prose.".into())]),
                    Block::Image {
                        asset_id: img_id.clone(),
                        alt: "Tall".into(),
                        caption: Some("Long caption in Volume One.".into()),
                    },
                ],
                children: Vec::new(),
            },
            LiteraryNode {
                id: NodeId(2),
                kind: NodeKind::Chapter,
                title: "Vol 2 Chapter".into(),
                blocks: vec![
                    Block::paragraph(vec![Inline::Text("Volume two prose.".into())]),
                    Block::Image {
                        asset_id: img_id.clone(),
                        alt: "Tall".into(),
                        caption: None,
                    },
                ],
                children: Vec::new(),
            },
        ],
        ..Default::default()
    };
    work.assets.insert(img_id.0.clone(), "image/png", png);

    let Some(mut sess) = common::make_session(work, true) else {
        return;
    };
    sess.set_physical_splits(vec![
        PhysicalSplitSpec {
            title: "Volume 1".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(1)],
            include_toc: None,
            toc: None,
        },
        PhysicalSplitSpec {
            title: "Volume 2".into(),
            subtitle: None,
            author_line: None,
            node_ids: vec![NodeId(2)],
            include_toc: None,
            toc: None,
        },
    ])
    .expect("split into 2 volumes");

    let inspected_v1 = sess.inspect_images(1).expect("inspect vol 1");
    let inspected_v2 = sess.inspect_images(2).expect("inspect vol 2");
    let d_v1 = inspected_v1.iter().find(|d| d.asset_id == img_id).unwrap();
    let d_v2 = inspected_v2.iter().find(|d| d.asset_id == img_id).unwrap();

    let compiled_v2 = sess.compile_and_inspect(2).expect("compile vol 2");
    let c_v2 = compiled_v2
        .image_warnings
        .iter()
        .find(|d| d.asset_id == img_id)
        .unwrap();

    assert_eq!(
        d_v2.effective_dpi, c_v2.effective_dpi,
        "inspect_images(2) must agree with analyze_document(2) effective_dpi"
    );
    assert_eq!(
        d_v2.limits, c_v2.limits,
        "inspect_images(2) must agree with analyze_document(2) limits"
    );
    // Vol 1 has a caption (smaller height budget) while Vol 2 does not (larger height budget).
    assert_ne!(
        d_v1.limits, d_v2.limits,
        "Vol 1 captioned vs Vol 2 uncaptioned height budgets should differ"
    );
}

#[test]
fn oversized_scan_survives_archiving_and_reports_its_page_until_hidden_or_replaced() {
    use base64::Engine;
    use quire_core::diagnostics::WarningDetail;
    use quire_core::images::{AssetBatchPayload, StagedBatchFileInput};

    // A single tiny frame on a 9,000 px square logical canvas.
    let scan = base64::engine::general_purpose::STANDARD
        .decode("R0lGODlhKCMoI4AAAAAAAP///ywAAAAAAQABAAACAUwAOw==")
        .unwrap();
    let id = AssetId("scan.gif".into());
    let mut assets = AssetStore::default();
    assets.insert("scan.gif", "image/gif", scan.clone());
    let work = Work {
        tree: vec![LiteraryNode {
            id: NodeId(1),
            kind: NodeKind::Chapter,
            title: "Art".into(),
            blocks: vec![
                Block::paragraph(vec![Inline::Text("Opening.".into())]),
                Block::Image {
                    asset_id: id.clone(),
                    alt: "Fold".into(),
                    caption: Some("Folding diagram".into()),
                },
            ],
            children: Vec::new(),
        }],
        assets,
        ..Default::default()
    };
    let Some(mut session) = common::make_session(work, true) else {
        return;
    };
    let placement = |placement| ImageSpecPatch {
        placement: Some(placement),
        grayscale: Some(true),
        ..Default::default()
    };
    for state in [
        ImagePlacement::Inline,
        ImagePlacement::FullPagePlate,
        ImagePlacement::Hidden,
    ] {
        session
            .configure_image(id.clone(), placement(state))
            .unwrap();
        let diag = session.compile_and_inspect(1).unwrap();
        let note = diag.structured_warnings.iter().find(|w| matches!(
            &w.detail, Some(WarningDetail::UnreadableImage { asset_id, .. }) if asset_id == &id.0
        ));
        if state == ImagePlacement::Hidden {
            assert!(note.is_none() && diag.image_warnings.is_empty());
        } else {
            let [image] = diag.image_warnings.as_slice() else {
                panic!("expected one image warning")
            };
            assert!(image.page.is_some());
            assert_eq!(note.unwrap().page, image.page);
            assert_eq!(image.raster_overflow.unwrap().width_px, 9000);
            assert_eq!(image.severity, DpiSeverity::Critical);
        }
    }
    session
        .configure_image(id.clone(), placement(ImagePlacement::Inline))
        .unwrap();
    session
        .replace_book_asset(&id, "image/png", common::make_png(1200, 1200))
        .unwrap();
    assert!(
        session
            .replace_book_asset(&id, "image/gif", scan.clone())
            .is_err()
    );
    let staged = session
        .stage_book_asset_batch(
            AssetBatchPayload::Files(vec![StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: scan,
                mime: Some("image/gif".into()),
                declared_size_bytes: None,
            }]),
            Some(1),
        )
        .unwrap();
    assert_eq!(staged.too_large_count, 1);
    assert!(staged.rows[0].raster_overflow.is_some());
    assert!(
        session
            .compile_and_inspect(1)
            .unwrap()
            .image_warnings
            .iter()
            .all(|i| i.raster_overflow.is_none())
    );
}
