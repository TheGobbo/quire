//! The pictures a layout adds, and what a page shows when one of them does not load.

use super::*;
use crate::diagnostics::{StructuredWarning, WarningDetail};
use crate::error::ErrorReason;
use crate::export::docx::export_docx;
use crate::images::ImageRole;
use crate::model::{AssetId, AssetStore};
use crate::policy::MAX_DOCX_RELATIONSHIPS;

const NOT_A_PICTURE: &[u8] = b"not a picture";

fn warnings_of(project: &Project) -> Vec<StructuredWarning> {
    export_docx(project, &book_args())
        .expect("export")
        .structured_warnings
}

/// The style and the words of each paragraph, and whether it holds a picture.
fn lines(parts: &Parts) -> Vec<(String, String, bool)> {
    let document = part(parts, "word/document.xml");
    w_all(document.root_element(), "p")
        .map(|p| {
            let has_picture = w_all(p, "drawing").next().is_some();
            (style_of(p).to_string(), words(p), has_picture)
        })
        .collect()
}

/// A book with ornaments and rules on its pages and none of the full-page art yet.
fn ornamented_book() -> (Project, AssetId) {
    let mut project = plain_book();
    let rose = project.custom_assets.insert(
        "rose.png",
        "image/png",
        make_rgb_image(24, 12, ImageFormat::Png),
    );
    let layout = &mut project.volumes[0].layout;
    layout.include_title_page = true;
    layout.include_end_page = true;
    for spec in [
        &mut layout.title_page_ornament,
        &mut layout.divider_ornament,
        &mut layout.end_page_ornament,
    ] {
        spec.asset = Some(rose.clone());
        spec.show_rule = true;
    }
    layout.added_pages = vec![added_page(
        AddedPageKind::Dedication,
        AddedPagePosition::AfterTitle,
        "For the reader",
    )];
    (project, rose)
}

fn set_page_art(project: &mut Project, art: &AssetId) {
    let layout = &mut project.volumes[0].layout;
    layout.title_page_asset = Some(art.clone());
    layout.end_page_asset = Some(art.clone());
    layout.divider_page_assets = [(NodeId(1), art.clone())].into();
    layout.added_pages[0].asset_id = Some(art.clone());
}

#[test]
fn a_page_whose_art_does_not_load_shows_all_that_it_shows_without_art() {
    let (plain, _) = ornamented_book();
    let expected = lines(&export(&plain));
    for (style_id, shown) in [
        ("QuireGeneratedTitle", 1),
        ("QuireGeneratedEnd", 1),
        ("QuireGeneratedAdded", 1),
        ("QuireGeneratedArt", 3),
        ("QuireGeneratedRule", 3),
    ] {
        let found = expected.iter().filter(|(id, ..)| id == style_id).count();
        assert_eq!(found, shown, "{style_id}");
    }

    for is_stored in [true, false] {
        let (mut project, _) = ornamented_book();
        let mut bad = AssetId("bad.png".into());
        if is_stored {
            bad = (project.custom_assets).insert("bad.png", "image/png", NOT_A_PICTURE.to_vec());
        }
        set_page_art(&mut project, &bad);
        let parts = export(&project);
        assert_well_formed(&parts);
        assert_eq!(lines(&parts), expected, "stored: {is_stored}");
        assert!(parts.values().all(|bytes| bytes != NOT_A_PICTURE));

        let warnings = warnings_of(&project);
        let [warning] = &warnings[..] else {
            panic!("one warning for one picture: {warnings:?}");
        };
        assert!(matches!(
            &warning.detail,
            Some(WarningDetail::UnreadableLayoutAsset {
                role: ImageRole::TitlePage,
                asset_id,
                ..
            }) if *asset_id == bad.0
        ));
    }
}

#[test]
fn art_that_loads_takes_the_place_of_the_words_of_its_page() {
    let (mut project, rose) = ornamented_book();
    set_page_art(&mut project, &rose);
    let parts = export(&project);
    assert_well_formed(&parts);
    let lines = lines(&parts);
    for gone in [
        "QuireGeneratedTitle",
        "QuireGeneratedEnd",
        "QuireGeneratedAdded",
        "QuireGeneratedRule",
    ] {
        assert!(lines.iter().all(|(id, ..)| id != gone), "{gone}");
    }
    // The title of the part stays, for the manuscript.
    let part_title = ("QuirePart".to_string(), "Title: 1".to_string(), false);
    assert!(lines.contains(&part_title));
    assert_eq!(lines.iter().filter(|(.., picture)| *picture).count(), 4);
    assert!(warnings_of(&project).is_empty());
}

#[test]
fn a_heading_whose_ornament_does_not_load_keeps_its_rule() {
    let mut project = with_layout(&plain_book(), |l| {
        l.chapter_heading_style = ChapterHeadingStyle::Ornamental;
        l.chapter_heading_ornament_position = ChapterHeadingOrnamentPosition::Below;
        l.divider_ornament.show_rule = false;
    });
    let rules = |project: &Project| {
        let lines = lines(&export(project));
        lines
            .iter()
            .filter(|(id, ..)| id == "QuireGeneratedRule")
            .count()
    };
    assert_eq!(rules(&project), 2);
    let store = &mut project.custom_assets;
    let rose = store.insert(
        "rose.png",
        "image/png",
        make_rgb_image(24, 12, ImageFormat::Png),
    );
    let bad = store.insert("bad.png", "image/png", NOT_A_PICTURE.to_vec());
    // An ornament under the title takes the place of the rule.
    project.volumes[0].layout.chapter_heading_ornament_asset = Some(rose);
    assert_eq!(rules(&project), 0);
    project.volumes[0].layout.chapter_heading_ornament_asset = Some(bad);
    assert_eq!(rules(&project), 2);
    assert_eq!(warnings_of(&project).len(), 1, "two chapters, one picture");
}

/// A scan that Quire cannot measure can still be one that Word shows, so the manuscript keeps it.
#[test]
fn a_picture_that_fails_as_art_stays_in_the_manuscript() {
    let mut project = plain_book();
    let work = project.work_mut().expect("literary");
    let scan = work
        .assets
        .insert("scan.png", "image/png", NOT_A_PICTURE.to_vec());
    work.tree[0].children[0].blocks.push(Block::Image {
        asset_id: scan.clone(),
        alt: "A scan".into(),
        caption: None,
    });
    let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    let held = |parts: &Parts| parts.values().filter(|b| *b == NOT_A_PICTURE).count();
    assert_eq!(held(&export_parts_with(&project, &clean)), 1);

    project.volumes[0].layout.include_title_page = true;
    project.volumes[0].layout.title_page_asset = Some(scan);
    let parts = export(&project);
    assert_eq!(held(&parts), 1);
    let lines = lines(&parts);
    assert!(lines.iter().any(|(id, ..)| id == "QuireGeneratedTitle"));
    let figures = lines
        .iter()
        .filter(|(id, _, pic)| id == "QuireFigure" && *pic);
    assert_eq!(figures.count(), 1);
}

/// A book of `count` distinct pictures and one footnote.
fn picture_book(count: usize) -> Project {
    let picture = make_rgb_image(1, 1, ImageFormat::Png);
    let mut assets = AssetStore::default();
    let mut blocks: Vec<Block> = (0..count)
        .map(|i| Block::Image {
            asset_id: assets.insert(format!("scan-{i:05}.png"), "image/png", picture.clone()),
            alt: String::new(),
            caption: None,
        })
        .collect();
    let note = Inline::Footnote(text("A note."));
    blocks.push(Block::paragraph(vec![Inline::Text("Prose.".into()), note]));
    Project::from_work(Work {
        tree: vec![node(1, NodeKind::Chapter, blocks, Vec::new())],
        assets,
        ..Default::default()
    })
}

fn relationship_targets(parts: &Parts) -> Vec<String> {
    let rels = part(parts, "word/_rels/document.xml.rels");
    rels.root_element()
        .children()
        .filter_map(|n| n.attribute("Target"))
        .map(str::to_string)
        .collect()
}

fn assert_refused_for_relationships(project: &Project, args: &ExportManuscriptArgs) {
    let error = export_docx(project, args).expect_err("too many relationships");
    assert!(
        matches!(
            error,
            SessionError::Rejected {
                reason: ErrorReason::DocxRelationshipLimit,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn a_file_never_has_more_relationships_than_an_import_reads() {
    let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    // Styles, numbering, settings and footnotes take the others.
    let most = MAX_DOCX_RELATIONSHIPS - 4;
    let full = picture_book(most);
    let parts = export_parts_with(&full, &clean);
    assert_eq!(relationship_targets(&parts).len(), MAX_DOCX_RELATIONSHIPS);
    assert_refused_for_relationships(&picture_book(most + 1), &clean);
    // The book fits by itself, and there is no room for what the layout adds.
    assert_refused_for_relationships(&full, &book_args());
}

#[test]
fn the_pictures_of_the_manuscript_come_before_those_of_the_layout() {
    let mut project = picture_book(3);
    let rose = project.custom_assets.insert(
        "rose.png",
        "image/png",
        make_rgb_image(24, 12, ImageFormat::Png),
    );
    let layout = &mut project.volumes[0].layout;
    layout.running_headers = true;
    layout.include_title_page = true;
    layout.title_page_asset = Some(rose);
    let targets = relationship_targets(&export(&project));
    let place = |start: &str| targets.iter().position(|t| t.starts_with(start));
    for (i, name) in ["0001", "0002", "0003", "0004"].iter().enumerate() {
        assert_eq!(place(&format!("media/img-{name}")), Some(4 + i));
    }
    assert!(place("header") > Some(7) && place("footer") > Some(7));
    // The fourth is the art of the title page, which comes first in the text.
    let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
    let clean_targets = relationship_targets(&export_parts_with(&project, &clean));
    assert_eq!(clean_targets, targets[..clean_targets.len()]);
}

/// An SVG comes with a picture for readers that cannot show it, which all the SVGs of a file share.
#[test]
fn the_picture_that_stands_in_for_an_svg_comes_with_those_that_need_it() {
    const SVG: &[u8] =
        br#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="12"><path d="M0 0h24v12z"/></svg>"#;
    let stand_in = "media/svg-fallback.png";
    for manuscript_has_svg in [false, true] {
        let mut project = picture_book(3);
        if manuscript_has_svg {
            let work = project.work_mut().expect("literary");
            let drawn = work
                .assets
                .insert("drawn.svg", "image/svg+xml", SVG.to_vec());
            work.tree[0].blocks.push(Block::Image {
                asset_id: drawn,
                alt: String::new(),
                caption: None,
            });
        }
        let clean = ExportManuscriptArgs::new(ExportManuscriptFormat::Docx);
        let clean = relationship_targets(&export_parts_with(&project, &clean));
        assert_eq!(clean.iter().any(|t| t == stand_in), manuscript_has_svg);

        let rose = (project.custom_assets).insert("rose.svg", "image/svg+xml", SVG.to_vec());
        let layout = &mut project.volumes[0].layout;
        layout.include_title_page = true;
        layout.title_page_asset = Some(rose);
        let parts = export(&project);
        assert_well_formed(&parts);
        let targets = relationship_targets(&parts);
        // An import that reads no further than the clean file goes has the whole manuscript.
        assert_eq!(targets[..clean.len()], clean);
        let added = &targets[clean.len()..];
        assert!(added.iter().any(|t| t.ends_with(".svg")), "{added:?}");
        assert_eq!(added.iter().any(|t| t == stand_in), !manuscript_has_svg);
    }
}
