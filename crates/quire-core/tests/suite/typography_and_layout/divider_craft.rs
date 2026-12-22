//! The ornament and rule of divider pages, checked on the laid-out pages, the divider preview,
//! the exported PDF, and the files a book is saved to.

use std::collections::{BTreeMap, HashSet};
use std::io::Read;

use quire_core::archive::export_project_archive;
use quire_core::diagnostics::{SpecialPageKind, StructuredWarning, WarningDetail};
use quire_core::error::{ErrorCode, SessionError};
use quire_core::export::{ExportManuscriptArgs, ExportManuscriptFormat};
use quire_core::images::{
    AssetBatchPayload, AssetBatchRowStatus, AssetBatchSelectionReport, DpiSeverity,
    ImageDiagnostic, ImageRole, StagedBatchFileInput,
};
use quire_core::model::{
    AssetId, AssetStore, ChapterHeadingOrnamentPosition as Position, LayoutSpec, NodeId,
    PhysicalBook, Project, Work,
};
use quire_core::session::{QuireSession, TypographyPatch};
use quire_core::typeset::{
    ChapterPreview, MemoryProfile, PreviewFormat, new_library, preview_divider_page,
};
use typst::visualize::ImageKind;

use super::chapter_craft::{
    MM, Picture, Printed, Rule, Run, chapter, compile, compile_with_diagnostics, first_book, part,
    printed, work_of,
};
use crate::common;

/// The outer container and the one inside it, as `(id, title, title size)`. Both print dividers.
const DIVIDERS: [(u32, &str, f64); 2] = [(10, "Volume One", 18.0), (20, "Part One", 16.0)];

fn divided_work(assets: AssetStore) -> Work {
    let inner = part(20, "Part One", vec![chapter(1, "Opening", 2)]);
    work_of(vec![part(10, "Volume One", vec![inner])], assets)
}

/// What one divider page prints.
struct Divider<'a> {
    title: &'a Run,
    pictures: Vec<&'a Picture>,
    rules: Vec<&'a Rule>,
}

impl Divider<'_> {
    // The title's line box, as the document preamble sets it.
    fn title_top(&self) -> f64 {
        self.title.y - 0.72 * self.title.size
    }

    fn title_bottom(&self) -> f64 {
        self.title.y + 0.28 * self.title.size
    }
}

fn divider<'a>(p: &'a Printed, title: &str, size: f64) -> Divider<'a> {
    let title = p.find(title, size);
    Divider {
        title,
        pictures: p.pictures.iter().filter(|i| i.page == title.page).collect(),
        rules: p.rules.iter().filter(|r| r.page == title.page).collect(),
    }
}

fn assert_mm(what: &str, got_pt: f64, want_mm: f64) {
    assert!(
        (got_pt / MM - want_mm).abs() < 0.1,
        "{what} prints {:.2} mm, want {want_mm} mm",
        got_pt / MM
    );
}

/// The gap is the space printed between the parts of a divider, measured between their edges:
/// the art's edge, the title's line box, and the rule. The whole stack is centered on the page's
/// text area.
#[test]
fn divider_parts_print_the_set_gap_apart_in_a_centered_stack() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let work = divided_work(assets);
    for position in [Position::Above, Position::Below] {
        for (gap_mm, height_mm, rule) in [(0.0, 10.0, true), (4.0, 14.0, true), (11.0, 25.0, false)]
        {
            let Some((doc, layout)) = compile(&work, |b| {
                b.layout.divider_ornament_asset = Some(art.clone());
                b.layout.divider_ornament_position = position;
                b.layout.divider_ornament_height_mm = height_mm;
                b.layout.divider_ornament_gap_mm = gap_mm;
                b.layout.divider_show_rule = rule;
            }) else {
                return;
            };
            let p = printed(&doc);
            for (_, title, size) in DIVIDERS {
                let what = |part: &str| format!("{title}, {position:?}, rule {rule}: {part}");
                let d = divider(&p, title, size);
                let [art] = d.pictures[..] else {
                    panic!("{}", what("one ornament"));
                };
                assert_mm(&what("art height"), art.height, height_mm);
                let (mut top, mut bottom) = (d.title_top(), d.title_bottom());
                if position == Position::Above {
                    assert_mm(&what("art to title"), top - (art.y + art.height), gap_mm);
                    top = art.y;
                } else {
                    assert_mm(&what("title to art"), art.y - bottom, gap_mm);
                    bottom = art.y + art.height;
                }
                assert_eq!(d.rules.len(), usize::from(rule), "{}", what("rule"));
                for line in d.rules {
                    assert_mm(&what("stack to rule"), line.y - bottom, gap_mm);
                    assert_mm(&what("rule length"), line.length, 34.0);
                    bottom = line.y;
                }
                let text_middle =
                    layout.margin_top_mm + (layout.trim_height_mm - layout.margin_bottom_mm);
                assert_mm(&what("stack middle"), top + bottom, text_middle);
            }
        }
    }
}

/// With no ornament a divider prints its title over the rule, and only its title once the rule is
/// off. Chapter pages print neither.
#[test]
fn a_divider_without_an_ornament_prints_its_title_and_the_rule_until_it_is_off() {
    let work = divided_work(AssetStore::default());
    for rule in [true, false] {
        let Some((doc, layout)) = compile(&work, |b| b.layout.divider_show_rule = rule) else {
            return;
        };
        let p = printed(&doc);
        assert!(p.pictures.is_empty());
        assert_eq!(p.rules.len(), if rule { DIVIDERS.len() } else { 0 });
        for (_, title, size) in DIVIDERS {
            let d = divider(&p, title, size);
            for line in &d.rules {
                assert_mm("title to rule", line.y - d.title_bottom(), 4.0);
                assert_mm("rule length", line.length, 34.0);
            }
            if !rule {
                assert_mm(
                    "title middle",
                    d.title_top() + d.title_bottom(),
                    layout.margin_top_mm + (layout.trim_height_mm - layout.margin_bottom_mm),
                );
            }
        }
    }
}

/// The opacity a picture was prepared at, from the strongest pixel of a PNG or the group opacity
/// of an SVG.
fn printed_opacity(picture: &Picture) -> f64 {
    match &picture.kind {
        ImageKind::Raster(raster) => {
            let rgba = image::load_from_memory(raster.data()).unwrap().to_rgba8();
            f64::from(rgba.pixels().map(|px| px.0[3]).max().unwrap()) / 255.0
        }
        ImageKind::Svg(svg) => {
            let text = std::str::from_utf8(svg.data()).unwrap();
            text.split_once(" opacity=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .map_or(1.0, |(value, _)| value.parse().unwrap())
        }
        ImageKind::Pdf(_) => panic!("unexpected PDF ornament"),
    }
}

const TALL_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 200"><rect width="100" height="200" fill="#2F5D3A"/></svg>"##;

/// Behind the title, the ornament is centered on the title and rule at the set height, prints at
/// the set opacity, and leaves the gap between title and rule alone.
#[test]
fn behind_divider_ornament_is_centered_on_the_title_and_prints_at_its_opacity() {
    let png = ("image/png", common::make_png(400, 200));
    let svg = ("image/svg+xml", TALL_SVG.as_bytes().to_vec());
    for ((mime, bytes), height_mm, opacity, rule) in [
        (&png, 30.0, 0.4, true),
        (&png, 30.0, 1.0, false),
        (&svg, 60.0, 0.25, true),
        (&svg, 3.0, 1.0, true),
    ] {
        let mut assets = AssetStore::default();
        let art = assets.insert("art", *mime, bytes.clone());
        let work = divided_work(assets);
        let Some((doc, _)) = compile(&work, |b| {
            b.layout.divider_ornament_asset = Some(art);
            b.layout.divider_ornament_position = Position::Behind;
            b.layout.divider_ornament_height_mm = height_mm;
            b.layout.divider_ornament_opacity = opacity;
            b.layout.divider_ornament_gap_mm = 7.0;
            b.layout.divider_show_rule = rule;
        }) else {
            return;
        };
        let p = printed(&doc);
        for (_, title, size) in DIVIDERS {
            let what = |part: &str| format!("{title}, {mime} at {opacity}: {part}");
            let d = divider(&p, title, size);
            let [art] = d.pictures[..] else {
                panic!("{}", what("one ornament"));
            };
            assert_mm(&what("art height"), art.height, height_mm);
            assert!(
                (printed_opacity(art) - opacity).abs() < 0.01,
                "{}",
                what("opacity")
            );
            let mut bottom = d.title_bottom();
            assert_eq!(d.rules.len(), usize::from(rule), "{}", what("rule"));
            for line in &d.rules {
                assert_mm(&what("title to rule"), line.y - bottom, 7.0);
                bottom = line.y;
            }
            assert_mm(
                &what("offset from the stack's middle"),
                (2.0 * art.y + art.height) - (d.title_top() + bottom),
                0.0,
            );
        }
    }
}

/// Chapter headings and dividers can print one picture behind their titles at two strengths.
#[test]
fn headings_and_dividers_print_a_shared_picture_at_their_own_opacity() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let work = divided_work(assets);
    let Some((doc, layout)) = compile(&work, |b| {
        b.layout.chapter_heading_ornament_asset = Some(art.clone());
        b.layout.chapter_heading_ornament_position = Position::Behind;
        b.layout.chapter_heading_ornament_opacity = 0.8;
        b.layout.divider_ornament_asset = Some(art);
        b.layout.divider_ornament_position = Position::Behind;
        b.layout.divider_ornament_opacity = 0.2;
    }) else {
        return;
    };
    let p = printed(&doc);
    for (title, size, opacity) in [
        ("Volume One", 18.0, 0.2),
        ("Part One", 16.0, 0.2),
        ("Opening", layout.chapter_title_size_pt, 0.8),
    ] {
        let d = divider(&p, title, size);
        let [art] = d.pictures[..] else {
            panic!("{title}: one ornament");
        };
        let got = printed_opacity(art);
        assert!((got - opacity).abs() < 0.01, "{title} prints at {got}");
    }
}

/// Full-page artwork replaces the title, ornament, and rule of its own divider only.
#[test]
fn full_page_artwork_replaces_the_ornament_and_rule_on_its_divider_only() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let plate = assets.insert("plate", "image/png", common::make_png(300, 400));
    let work = divided_work(assets);
    let Some((doc, _)) = compile(&work, |b| {
        b.layout.divider_ornament_asset = Some(art);
        b.layout.divider_page_assets = BTreeMap::from([(NodeId(10), plate)]);
    }) else {
        return;
    };
    let p = printed(&doc);
    assert!(
        !p.runs.iter().any(|r| r.text == "Volume One"),
        "the artwork replaces the title"
    );
    let inner = divider(&p, "Part One", 16.0);
    assert_eq!((inner.pictures.len(), inner.rules.len()), (1, 1));
    assert_eq!(
        (p.pictures.len(), p.rules.len()),
        (2, 1),
        "one full page and one ornament"
    );
}

/// Every way a divider can be set, as the book `edit` that sets it.
fn divider_settings(art: &AssetId) -> Vec<impl Fn(&mut PhysicalBook) + use<>> {
    let mut settings = Vec::new();
    for (position, opacity) in [
        (None, 1.0),
        (Some(Position::Above), 1.0),
        (Some(Position::Below), 1.0),
        (Some(Position::Behind), 1.0),
        (Some(Position::Behind), 0.35),
    ] {
        for rule in [true, false] {
            let art = art.clone();
            settings.push(move |b: &mut PhysicalBook| {
                let l = &mut b.layout;
                l.divider_ornament_asset = position.map(|_| art.clone());
                l.divider_ornament_position = position.unwrap_or(Position::Below);
                l.divider_ornament_opacity = opacity;
                l.divider_ornament_height_mm = 20.0;
                l.divider_show_rule = rule;
            });
        }
    }
    settings
}

fn preview(work: &Work, id: u32, edit: impl FnOnce(&mut PhysicalBook)) -> Option<ChapterPreview> {
    let fonts = common::load_test_font()?;
    let project = Project::from_work(work.clone());
    let book = first_book(&project, edit);
    let work = project.work().unwrap();
    let preview = preview_divider_page(
        work,
        &book,
        work.find_node(NodeId(id)).unwrap(),
        &fonts,
        &new_library(),
        &AssetStore::default(),
        &project.image_overrides,
        PreviewFormat::Svg,
        MemoryProfile::Balanced,
    )
    .expect("divider preview");
    Some(preview)
}

/// The divider preview is the page the book prints, whatever the ornament and rule are set to.
#[test]
fn divider_preview_is_the_page_the_book_prints_for_every_ornament_and_rule() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let work = divided_work(assets);
    let mut seen = HashSet::new();
    for edit in divider_settings(&art) {
        let Some((doc, _)) = compile(&work, &edit) else {
            return;
        };
        let p = printed(&doc);
        for (id, title, size) in DIVIDERS {
            let page = &doc.pages()[p.find(title, size).page];
            let book_svg = typst_svg::svg(page, &typst_svg::SvgOptions::default());
            let preview = preview(&work, id, &edit).unwrap();
            assert!(
                preview.svgs == [book_svg.clone()],
                "{title}: the preview differs from the printed page"
            );
            assert!(
                seen.insert(book_svg),
                "{title}: two settings print the same page"
            );
        }
    }
}

/// How many pictures and rules one page of `pdf` draws.
fn drawn(pdf: &[u8], page: usize) -> (usize, usize) {
    let doc = lopdf::Document::load_mem(pdf).expect("valid PDF");
    let id = doc.get_pages()[&(page as u32)];
    let ops = doc.get_and_decode_page_content(id).unwrap().operations;
    let count = |name: &str| ops.iter().filter(|op| op.operator == name).count();
    (count("Do"), count("S"))
}

#[test]
fn the_exported_pdf_draws_the_divider_ornament_and_rule() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 200));
    let Some(mut session) = common::make_session(divided_work(assets), true) else {
        return;
    };
    for position in [
        None,
        Some(Position::Above),
        Some(Position::Below),
        Some(Position::Behind),
    ] {
        for rule in [true, false] {
            session
                .set_typography(
                    1,
                    TypographyPatch {
                        divider_ornament_asset: Some(position.map(|_| art.clone())),
                        divider_ornament_position: position,
                        divider_ornament_opacity: Some(0.5),
                        divider_show_rule: Some(rule),
                        ..Default::default()
                    },
                )
                .unwrap();
            let diagnostics = session.compile_and_inspect(1).unwrap();
            let pdf = session.compiled_pdf(1).unwrap();
            let dividers: Vec<_> = diagnostics
                .special_pages
                .iter()
                .filter(|p| p.kind == SpecialPageKind::DividerPage)
                .collect();
            assert_eq!(dividers.len(), DIVIDERS.len());
            for marker in dividers {
                assert_eq!(
                    drawn(pdf, marker.page),
                    (usize::from(position.is_some()), usize::from(rule)),
                    "{}: {position:?}, rule {rule}",
                    marker.title
                );
            }
        }
    }
}

fn ornament_warnings(warnings: &[StructuredWarning]) -> Vec<&WarningDetail> {
    warnings
        .iter()
        .filter_map(|w| w.detail.as_ref())
        .filter(|d| {
            matches!(
                d,
                WarningDetail::UnreadableLayoutAsset { .. }
                    | WarningDetail::HeadingOrnamentNotFaded { .. }
            )
        })
        .collect()
}

/// An ornament whose file is damaged or gone leaves the plain title and rule. The damaged one is
/// reported by the book and by the preview of each divider that would print it, and by nothing
/// else.
#[test]
fn an_ornament_that_does_not_load_leaves_the_plain_divider_and_is_reported_where_it_would_print() {
    let mut assets = AssetStore::default();
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let plate = assets.insert("plate", "image/png", common::make_png(300, 400));
    let work = divided_work(assets);
    let Some((plain, _)) = compile(&work, |_| {}) else {
        return;
    };
    let plain_text = printed(&plain).find("Part One", 16.0).y;
    let unreadable = |warnings: &[StructuredWarning]| {
        let found = ornament_warnings(warnings);
        for detail in &found {
            assert!(
                matches!(
                    detail,
                    WarningDetail::UnreadableLayoutAsset {
                        role: ImageRole::DividerOrnament,
                        asset_id,
                        ..
                    } if *asset_id == bad.0
                ),
                "{detail:?}"
            );
        }
        found.len()
    };
    for (asset, reported) in [(bad.clone(), 1), (AssetId("gone".into()), 0)] {
        for position in [Position::Above, Position::Below, Position::Behind] {
            let edit = |b: &mut PhysicalBook| {
                b.layout.divider_ornament_asset = Some(asset.clone());
                b.layout.divider_ornament_position = position;
                b.layout.divider_ornament_opacity = 0.5;
                b.layout.divider_page_assets = BTreeMap::from([(NodeId(10), plate.clone())]);
            };
            let (doc, diagnostics, _) = compile_with_diagnostics(&work, edit).unwrap();
            let p = printed(&doc);
            let d = divider(&p, "Part One", 16.0);
            assert_eq!(d.title.y, plain_text, "{asset:?} {position:?}");
            assert_eq!((d.pictures.len(), d.rules.len()), (0, 1));
            assert_eq!(unreadable(&diagnostics.structured_warnings), reported);
            for (id, expected) in [(10, 0), (20, reported)] {
                let preview = preview(&work, id, edit).unwrap();
                assert_eq!(
                    unreadable(&preview.structured_warnings),
                    expected,
                    "preview of {id}"
                );
            }
        }
    }
    // Full-page artwork on every divider, or no divider at all, leaves nowhere to print it.
    let covered = compile_with_diagnostics(&work, |b| {
        b.layout.divider_ornament_asset = Some(bad.clone());
        b.layout.divider_page_assets =
            BTreeMap::from([(NodeId(10), plate.clone()), (NodeId(20), plate.clone())]);
    });
    let undivided = compile_with_diagnostics(
        &work_of(vec![chapter(1, "Opening", 2)], work.assets.clone()),
        |b| b.layout.divider_ornament_asset = Some(bad.clone()),
    );
    for (_, diagnostics, _) in [covered, undivided].into_iter().flatten() {
        assert_eq!(unreadable(&diagnostics.structured_warnings), 0);
    }
}

/// Full-page artwork that does not load falls back to the title, which then prints the ornament
/// in the book and in the preview.
#[test]
fn a_divider_whose_artwork_does_not_load_prints_its_title_and_ornament() {
    let mut assets = AssetStore::default();
    let art = assets.insert("art", "image/png", common::make_png(400, 100));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let work = divided_work(assets);
    let edit = |b: &mut PhysicalBook| {
        b.layout.divider_ornament_asset = Some(art.clone());
        b.layout.divider_page_assets = BTreeMap::from([(NodeId(10), bad.clone())]);
    };
    let Some((doc, _)) = compile(&work, edit) else {
        return;
    };
    let p = printed(&doc);
    let d = divider(&p, "Volume One", 18.0);
    assert_eq!((d.pictures.len(), d.rules.len()), (1, 1));
    let page = &doc.pages()[d.title.page];
    let preview = preview(&work, 10, edit).unwrap();
    assert!(preview.svgs == [typst_svg::svg(page, &typst_svg::SvgOptions::default())]);
}

/// A picture that cannot be faded prints at full strength, and the warning names the ornament it
/// is set as.
#[test]
fn an_ornament_that_cannot_be_faded_is_reported_for_its_own_slot() {
    // An SVG with no children has nothing to fade.
    let blank = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"/>"#;
    let mut assets = AssetStore::default();
    let blank = assets.insert("blank.svg", "image/svg+xml", blank.to_vec());
    let work = divided_work(assets);
    for (heading, divider, opacity) in [
        (true, false, 0.5),
        (false, true, 0.5),
        (true, true, 0.5),
        (true, true, 1.0),
    ] {
        let edit = |b: &mut PhysicalBook| {
            let l = &mut b.layout;
            l.chapter_heading_ornament_asset = heading.then(|| blank.clone());
            l.chapter_heading_ornament_position = Position::Behind;
            l.chapter_heading_ornament_opacity = opacity;
            l.divider_ornament_asset = divider.then(|| blank.clone());
            l.divider_ornament_position = Position::Behind;
            l.divider_ornament_opacity = opacity;
        };
        let Some((_, diagnostics, _)) = compile_with_diagnostics(&work, edit) else {
            return;
        };
        let roles = |warnings: &[StructuredWarning]| -> Vec<ImageRole> {
            ornament_warnings(warnings)
                .into_iter()
                .map(|detail| match detail {
                    WarningDetail::HeadingOrnamentNotFaded { role, asset_id } => {
                        assert_eq!(*asset_id, blank.0);
                        *role
                    }
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let faded = opacity < 1.0;
        let expected: Vec<ImageRole> = [
            (heading && faded, ImageRole::ChapterHeadingOrnament),
            (divider && faded, ImageRole::DividerOrnament),
        ]
        .into_iter()
        .filter_map(|(warns, role)| warns.then_some(role))
        .collect();
        assert_eq!(roles(&diagnostics.structured_warnings), expected);
        let preview = preview(&work, 10, edit).unwrap();
        assert_eq!(
            roles(&preview.structured_warnings),
            (divider && faded)
                .then_some(ImageRole::DividerOrnament)
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

/// The settings always report the ornament's print resolution. The compiled book reports it on
/// the first divider that prints it, and a replacement is measured only while one does. Artwork
/// that does not load covers no divider.
#[test]
fn divider_ornament_resolution_follows_the_dividers_that_print_it() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let Some(mut session) = common::make_session(divided_work(assets), true) else {
        return;
    };
    let ornament = |rows: &[ImageDiagnostic]| -> Option<ImageDiagnostic> {
        rows.iter()
            .find(|d| d.role == ImageRole::DividerOrnament)
            .cloned()
    };
    let batch = |session: &mut QuireSession| {
        let review = session
            .stage_book_asset_batch(
                AssetBatchPayload::Files(vec![StagedBatchFileInput {
                    filename: stamp.0.clone(),
                    bytes: common::make_png(64, 64),
                    mime: None,
                    declared_size_bytes: None,
                }]),
                None,
            )
            .unwrap();
        (review.rows[0].dpi_before, review.rows[0].dpi_after)
    };
    // The artwork of the outer and the inner divider.
    for artwork in [
        [None, None],
        [Some(&plate), None],
        [Some(&plate), Some(&plate)],
        [Some(&bad), Some(&plate)],
        [Some(&plate), Some(&bad)],
    ] {
        let dividers = [10, 20].into_iter().zip(artwork);
        let first = dividers
            .clone()
            .find_map(|(id, art)| (art != Some(&plate)).then_some(id));
        let settings = session
            .set_typography(
                1,
                TypographyPatch {
                    divider_ornament_asset: Some(Some(stamp.clone())),
                    divider_ornament_height_mm: Some(20.32),
                    divider_page_assets: dividers
                        .map(|(id, art)| (NodeId(id), art.cloned()))
                        .collect(),
                    ..Default::default()
                },
            )
            .unwrap();
        let set = ornament(&settings.artwork_diagnostics).expect("the settings report it");
        assert_eq!(set.effective_dpi, Some(40.0));
        assert_eq!(set.severity, DpiSeverity::Critical);
        assert!(set.note.unwrap().contains("lower the ornament height"));

        let compiled = session.compile_and_inspect(1).unwrap();
        let printed = ornament(&compiled.image_warnings);
        let first_page = first.map(|id| {
            compiled
                .special_pages
                .iter()
                .find(|p| p.kind == SpecialPageKind::DividerPage && p.node_id == Some(NodeId(id)))
                .unwrap()
                .page
        });
        assert_eq!(printed.as_ref().and_then(|d| d.page), first_page);
        assert_eq!(
            printed.map(|d| d.effective_dpi),
            first.map(|_| Some(40.0)),
            "{artwork:?}"
        );
        assert_eq!(
            batch(&mut session),
            match first {
                Some(_) => (Some(40.0), Some(80.0)),
                None => (None, None),
            },
            "{artwork:?}"
        );
    }
}

/// A batch can repair the artwork of the one divider that showed its title and replace the ornament
/// printed there. Before and After follow the files each of them has.
#[test]
fn a_repaired_divider_plate_ends_the_use_of_its_ornament_after_the_batch() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let new_plate = common::make_png(1200, 1601);
    let (old_stamp, new_stamp) = (common::make_png(32, 32), common::make_png(64, 64));
    // The inner divider, the files of the batch, and the resolution of the ornament.
    for (inner, files, before, after) in [
        (
            Some(&plate),
            vec![(&bad, &new_plate), (&stamp, &new_stamp)],
            Some(40.0),
            None,
        ),
        (
            Some(&plate),
            vec![(&bad, &new_plate), (&stamp, &old_stamp)],
            Some(40.0),
            None,
        ),
        (
            Some(&plate),
            vec![(&stamp, &new_stamp)],
            Some(40.0),
            Some(80.0),
        ),
        // The inner divider still shows its title.
        (
            None,
            vec![(&bad, &new_plate), (&stamp, &new_stamp)],
            Some(40.0),
            Some(80.0),
        ),
    ] {
        let Some(mut session) = common::make_session(divided_work(assets.clone()), true) else {
            return;
        };
        let settings = TypographyPatch {
            divider_ornament_asset: Some(Some(stamp.clone())),
            divider_ornament_height_mm: Some(20.32),
            divider_page_assets: BTreeMap::from([
                (NodeId(10), Some(bad.clone())),
                (NodeId(20), inner.cloned()),
            ]),
            ..Default::default()
        };
        session.set_typography(1, settings).unwrap();
        let files: Vec<_> = (files.into_iter())
            .map(|(id, bytes)| StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: bytes.clone(),
                mime: None,
                declared_size_bytes: None,
            })
            .collect();
        let review = session
            .stage_book_asset_batch(AssetBatchPayload::Files(files), None)
            .unwrap();
        // Everything selected, the preview of the selection measures what staging measured.
        let all = session.preview_book_asset_batch(&review.batch_id, None, None);
        let staged: Vec<_> = (review.rows.iter())
            .filter(|row| row.status == AssetBatchRowStatus::Matched)
            .map(|row| {
                let before = (row.dpi_before, row.severity_before);
                let after = (row.dpi_after, row.severity_after);
                (row.matched_asset_id.clone().unwrap(), before, after)
            })
            .collect();
        assert_eq!(resolutions(all.unwrap()), staged);
        let row = |id: &AssetId| {
            (review.rows.iter()).find(|row| row.matched_asset_id.as_ref() == Some(id))
        };
        let ornament = row(&stamp).unwrap();
        assert_eq!((ornament.dpi_before, ornament.dpi_after), (before, after));
        assert_eq!(ornament.severity_after.is_some(), after.is_some());
        if let Some(repaired) = row(&bad) {
            let severity = (repaired.severity_before, repaired.severity_after);
            assert_eq!(
                severity,
                (Some(DpiSeverity::Critical), Some(DpiSeverity::Ok))
            );
            assert!(repaired.dpi_before.is_none() && repaired.dpi_after.is_some());
        }

        // The compiled book agrees with both sides.
        let printed = |session: &mut QuireSession| {
            let compiled = session.compile_and_inspect(1).unwrap();
            let mut rows = compiled.image_warnings.into_iter();
            rows.find(|d| d.role == ImageRole::DividerOrnament)
                .and_then(|d| d.effective_dpi)
        };
        assert_eq!(printed(&mut session), before);
        session
            .apply_book_asset_batch(&review.batch_id, None, None)
            .unwrap();
        assert_eq!(printed(&mut session), after);
    }
}

type Resolution = (Option<f64>, Option<DpiSeverity>);

/// Every illustration of a previewed selection, with the values before and after.
fn resolutions(preview: AssetBatchSelectionReport) -> Vec<(AssetId, Resolution, Resolution)> {
    (preview.dpi.into_iter())
        .map(|row| {
            let before = (row.dpi_before, row.severity_before);
            (row.asset_id, before, (row.dpi_after, row.severity_after))
        })
        .collect()
}

/// Whether a repaired plate covers its divider depends on whether it is selected, and so does the
/// resolution of the ornament there. The review shows what applying its selection prints.
#[test]
fn the_after_of_an_ornament_follows_the_plates_selected_with_it() {
    let stamp = AssetId("stamp.png".into());
    let mut assets = AssetStore::default();
    assets.insert(stamp.0.clone(), "image/png", common::make_png(32, 32));
    let plate = assets.insert("plate.png", "image/png", common::make_png(1200, 1600));
    let bad = assets.insert("bad.png", "image/png", b"not a picture".to_vec());
    let Some(mut session) = common::make_session(divided_work(assets), true) else {
        return;
    };
    let settings = TypographyPatch {
        divider_ornament_asset: Some(Some(stamp.clone())),
        divider_ornament_height_mm: Some(20.32),
        divider_page_assets: BTreeMap::from([
            (NodeId(10), Some(bad.clone())),
            (NodeId(20), Some(plate)),
        ]),
        ..Default::default()
    };
    session.set_typography(1, settings).unwrap();
    let printed = |session: &mut QuireSession| {
        let compiled = session.compile_and_inspect(1).unwrap();
        (compiled.image_warnings.into_iter())
            .find(|d| d.role == ImageRole::DividerOrnament)
            .map(|d| (d.effective_dpi, Some(d.severity)))
    };
    let low = (Some(40.0), Some(DpiSeverity::Critical));
    let sharper = (Some(80.0), Some(DpiSeverity::Critical));
    let not_printed = (None, None);
    let broken = (None, Some(DpiSeverity::Critical));
    // The files put in place, what the review says of the ornament, and what the book then prints.
    for (selected, after, prints) in [
        (vec![&bad, &stamp], not_printed, None),
        (vec![&stamp], sharper, Some(sharper)),
        // Left out, the new ornament still shows what ticking it would print.
        (vec![&bad], not_printed, None),
        (vec![], sharper, Some(low)),
    ] {
        let files = [(&bad, (1200, 1601)), (&stamp, (64, 64))].map(|(id, (width, height))| {
            StagedBatchFileInput {
                filename: id.0.clone(),
                bytes: common::make_png(width, height),
                mime: None,
                declared_size_bytes: None,
            }
        });
        let batch = session
            .stage_book_asset_batch(AssetBatchPayload::Files(files.into()), None)
            .unwrap();
        let ids: Vec<AssetId> = selected.into_iter().cloned().collect();
        let preview = session
            .preview_book_asset_batch(&batch.batch_id, Some(&ids), None)
            .unwrap();
        assert_eq!(preview.projected_delta_bytes == 0, ids.is_empty());
        let mut rows = resolutions(preview);
        rows.sort_by_key(|(id, ..)| id != &stamp);
        let [ornament, repaired] = &rows[..] else {
            panic!("both illustrations are measured: {rows:?}");
        };
        assert_eq!(*ornament, (stamp.clone(), low, after), "{ids:?}");
        assert_eq!((&repaired.0, repaired.1), (&bad, broken));
        assert_eq!(repaired.2.1, Some(DpiSeverity::Ok), "{ids:?}");

        assert_eq!(printed(&mut session), Some(low));
        let applied = session.apply_book_asset_batch(&batch.batch_id, Some(&ids), None);
        if ids.is_empty() {
            assert!(matches!(applied, Err(SessionError::InvalidInput(_))));
        }
        assert_eq!(printed(&mut session), prints, "{ids:?}");
        if applied.is_ok() {
            session.undo().unwrap();
        }
    }
}

/// A divider setting takes the values inside its bounds and refuses the rest without changing the
/// book. An ornament has to be in the project, a blank ID or `null` clears it, and an omitted key
/// keeps it.
#[test]
fn divider_settings_refuse_what_they_cannot_print_and_keep_what_a_patch_omits() {
    let Some(mut session) = common::make_session(divided_work(AssetStore::default()), true) else {
        return;
    };
    session
        .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
        .unwrap();
    let patch = |json: &str| serde_json::from_str::<TypographyPatch>(json).unwrap();
    let set = session
        .set_typography(
            1,
            patch(
                r#"{"divider_ornament_asset": "  fleuron ", "divider_ornament_position": "behind",
                    "divider_ornament_height_mm": 60, "divider_ornament_opacity": 0.1,
                    "divider_ornament_gap_mm": 20, "divider_show_rule": false}"#,
            ),
        )
        .unwrap()
        .layout;
    assert_eq!(set.divider_ornament_asset, Some(AssetId("fleuron".into())));
    assert_eq!(set.divider_ornament_position, Position::Behind);
    assert_eq!(
        (
            set.divider_ornament_height_mm,
            set.divider_ornament_opacity,
            set.divider_ornament_gap_mm,
            set.divider_show_rule
        ),
        (60.0, 0.1, 20.0, false)
    );
    for refused in [
        r#"{"divider_ornament_height_mm": 2.9}"#,
        r#"{"divider_ornament_height_mm": 60.1}"#,
        r#"{"divider_ornament_opacity": 0.09}"#,
        r#"{"divider_ornament_opacity": 1.01}"#,
        r#"{"divider_ornament_gap_mm": -0.1}"#,
        r#"{"divider_ornament_gap_mm": 20.1}"#,
        r#"{"divider_ornament_asset": "not-in-the-project"}"#,
    ] {
        let error = session.set_typography(1, patch(refused)).unwrap_err();
        assert_eq!(error.code(), ErrorCode::InvalidInput, "{refused}: {error}");
        assert_eq!(
            session.get_volume_settings(1).unwrap().layout,
            set,
            "{refused}"
        );
    }
    for cleared in [
        r#"{"divider_ornament_asset": null}"#,
        r#"{"divider_ornament_asset": "  "}"#,
    ] {
        let layout = session.set_typography(1, patch(cleared)).unwrap().layout;
        assert_eq!(layout.divider_ornament_asset, None, "{cleared}");
        assert_eq!(layout.divider_ornament_position, Position::Behind);
        session.undo().unwrap();
    }
    let kept = session
        .set_typography(1, patch(r#"{"divider_show_rule": true}"#))
        .unwrap();
    assert_eq!(
        kept.layout.divider_ornament_asset,
        set.divider_ornament_asset
    );
}

/// A layout stored before dividers had these settings reads as their defaults.
#[test]
fn a_layout_stored_without_divider_settings_reads_as_their_defaults() {
    let mut stored = serde_json::to_value(LayoutSpec::default()).unwrap();
    let fields = stored.as_object_mut().unwrap();
    let before = fields.len();
    fields.retain(|key, _| !key.starts_with("divider_ornament") && key != "divider_show_rule");
    assert!(
        before - fields.len() >= 5,
        "the settings are stored by name"
    );
    let layout: LayoutSpec = serde_json::from_value(stored).unwrap();
    assert_eq!(layout, LayoutSpec::default());
}

/// A bug report tells which titles print an ornament, each from its own setting.
#[test]
fn a_bug_report_tells_which_titles_print_an_ornament() {
    let Some(mut session) = common::make_session(divided_work(AssetStore::default()), true) else {
        return;
    };
    session
        .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
        .unwrap();
    let slot = |set: bool| Some(set.then(|| AssetId("fleuron".into())));
    for (heading, divider) in [(false, false), (true, false), (false, true)] {
        let patch = TypographyPatch {
            chapter_heading_ornament_asset: slot(heading),
            divider_ornament_asset: slot(divider),
            ..Default::default()
        };
        session.set_typography(1, patch).unwrap();
        let summary = session.export_trace_report().project_summary.unwrap();
        let layout = &summary.volumes[0].layout;
        assert_eq!(
            (
                layout.has_chapter_heading_ornament_asset,
                layout.has_divider_ornament_asset
            ),
            (heading, divider)
        );
    }
}

/// A saved book carries the ornament's file and settings, and the Typst source of the same book
/// prints it. A damaged file is reported there as it is in the compiled book.
#[test]
fn a_saved_book_and_its_typst_source_carry_the_divider_ornament() {
    let Some(mut session) = common::make_session(divided_work(AssetStore::default()), true) else {
        return;
    };
    session
        .add_custom_asset("fleuron", "image/svg+xml", TALL_SVG.as_bytes().to_vec())
        .unwrap();
    let saved = session
        .set_typography(
            1,
            TypographyPatch {
                divider_ornament_asset: Some(Some(AssetId("fleuron".into()))),
                divider_ornament_position: Some(Position::Above),
                divider_ornament_height_mm: Some(21.0),
                divider_ornament_gap_mm: Some(6.0),
                divider_show_rule: Some(false),
                ..Default::default()
            },
        )
        .unwrap()
        .layout;
    let archive = session.export_project_archive().unwrap();
    let mut reopened = QuireSession::new();
    reopened.add_font_bytes(common::load_test_font_bytes().unwrap());
    reopened.load_project_archive(&archive).unwrap();
    assert_eq!(reopened.get_volume_settings(1).unwrap().layout, saved);
    let divider = |session: &mut QuireSession| {
        session
            .preview_chapter_window(1, Some(NodeId(10)), 1, 0, false, PreviewFormat::Svg)
            .unwrap()
            .svgs
    };
    assert!(divider(&mut reopened) == divider(&mut session));

    let bundle = |session: &mut QuireSession| {
        let args = ExportManuscriptArgs::new(ExportManuscriptFormat::TypstBundle);
        let out = session.export_manuscript(&args).unwrap();
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&out.bytes)).unwrap();
        let mut source = String::new();
        zip.by_name("main.typ")
            .unwrap()
            .read_to_string(&mut source)
            .unwrap();
        (source, out.structured_warnings)
    };
    let (source, warnings) = bundle(&mut reopened);
    assert_eq!(source.matches("divider-ornament").count(), 1);
    assert!(ornament_warnings(&warnings).is_empty(), "{warnings:?}");

    let mut project = reopened.project().unwrap().clone();
    project
        .custom_assets
        .insert("fleuron", "image/svg+xml", b"<svg".to_vec());
    let mut damaged = QuireSession::new();
    damaged.add_font_bytes(common::load_test_font_bytes().unwrap());
    damaged
        .load_project_archive(&export_project_archive(&project).unwrap())
        .unwrap();
    let (source, warnings) = bundle(&mut damaged);
    assert_eq!(source.matches("divider-ornament").count(), 0);
    assert!(
        matches!(
            ornament_warnings(&warnings)[..],
            [WarningDetail::UnreadableLayoutAsset {
                role: ImageRole::DividerOrnament,
                ..
            }]
        ),
        "{warnings:?}"
    );
}
