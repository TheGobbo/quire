//! Pictures that print sets on pages of their own, and the captions of those in the text.

use super::*;
use crate::model::{AssetId, ImagePlacement, ImageRotation, ImageSpec, PageArtworkFit};

const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WPG: &str = "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";

fn plate() -> ImageSpec {
    ImageSpec {
        placement: ImagePlacement::FullPagePlate,
        ..ImageSpec::default()
    }
}

fn picture(id: &str) -> Block {
    Block::Image {
        asset_id: AssetId(id.into()),
        alt: String::new(),
        caption: None,
    }
}

fn prose(s: &str) -> Block {
    Block::paragraph(text(s))
}

/// Chapters 1, 2, … with these blocks, which can show `wide.png`, twice as wide as high.
fn book(chapters: Vec<Vec<Block>>, spec: ImageSpec) -> Project {
    let mut work = Work {
        tree: (1..)
            .zip(chapters)
            .map(|(id, blocks)| node(id, NodeKind::Chapter, blocks, Vec::new()))
            .collect(),
        ..Default::default()
    };
    let png = make_rgb_image(40, 20, ImageFormat::Png);
    let wide = work.assets.insert("wide.png", "image/png", png);
    let mut project = Project::from_work(work);
    project.image_overrides.insert(wide, spec);
    let layout = &mut project.volumes[0].layout;
    layout.running_headers = true;
    layout.divider_ornament.show_rule = false;
    project
}

/// The words of each section, `#` for a picture, with how it starts and whether its first page is
/// one that opens a chapter.
fn outline(parts: &Parts) -> Vec<(Vec<String>, String, bool)> {
    let document = part(parts, "word/document.xml");
    sections(&document)
        .iter()
        .map(|(content, props)| {
            let shown = content
                .iter()
                .map(|p| match w_all(*p, "drawing").next() {
                    Some(_) => "#".to_string(),
                    None => words(*p),
                })
                .collect();
            let start = w_val(*props, "type").expect("type").to_string();
            (shown, start, w_child(*props, "titlePg").is_some())
        })
        .collect()
}

fn section(shown: &[&str], start: &str, opens: bool) -> (Vec<String>, String, bool) {
    let shown = shown.iter().map(|s| s.to_string()).collect();
    (shown, start.to_string(), opens)
}

/// `w:pgMar` of the only section with a picture.
fn plate_page<'a>(document: &'a roxmltree::Document<'_>) -> Node<'a, 'a> {
    let with_picture =
        |content: &[Node<'_, '_>]| (content.iter()).any(|p| w_all(*p, "drawing").next().is_some());
    let (_, props) = sections(document)
        .into_iter()
        .find(|(content, _)| with_picture(content))
        .expect("plate");
    let id = props.id();
    document.get_node(id).expect("section")
}

#[test]
fn a_plate_has_a_page_of_its_own_and_the_text_goes_on_after_it() {
    let chapter = vec![
        prose("Before."),
        picture("wide.png"),
        prose("Figure 1."),
        prose("After it."),
    ];
    let project = with_layout(&book(vec![chapter], plate()), |l| {
        l.chapter_start = ChapterStart::Recto
    });
    let parts = export(&project);
    assert_well_formed(&parts);
    let shown = outline(&parts);
    let at = shown.len() - 3;
    assert_eq!(
        shown[at..],
        [
            section(&["Title: 1", "Before."], "oddPage", true),
            section(&["#", "Figure 1."], "nextPage", false),
            section(&["After it."], "nextPage", false),
        ]
    );

    // The page of the plate has neither head nor number, and the next one has those of the chapter.
    let document = part(&parts, "word/document.xml");
    let found = sections(&document);
    let [.., (_, opening), (_, plate), (_, rest)] = &found[..] else {
        panic!("three sections");
    };
    for kind in ["headerReference", "footerReference"] {
        for page in ["default", "even"] {
            let (_, words, fields) = margin_line(&parts, &margin_part(&parts, *plate, kind, page));
            assert!(words.is_empty() && fields.is_empty());
            assert_eq!(
                margin_part(&parts, *rest, kind, page),
                margin_part(&parts, *opening, kind, page)
            );
        }
    }
}

#[test]
fn plates_in_a_row_and_at_the_edges_of_a_chapter_leave_no_blank_section() {
    let two = |s: &str| vec![picture("wide.png"), picture("wide.png"), prose(s)];
    let introduction = node(1, NodeKind::Part, two("Introduction."), {
        let last = vec![prose("Chapter."), picture("wide.png")];
        vec![node(2, NodeKind::Chapter, last, Vec::new())]
    });
    let mut project = book(Vec::new(), plate());
    project.work_mut().expect("literary").tree = vec![introduction];
    project.volumes[0].node_ids = vec![NodeId(1), NodeId(2)];
    let parts = export(&with_layout(&project, |l| {
        l.chapter_start = ChapterStart::Recto
    }));
    assert_well_formed(&parts);
    let shown = outline(&parts);
    let at = shown
        .iter()
        .position(|(words, ..)| words[..] == ["Title: 1"])
        .expect("divider");
    assert_eq!(
        shown[at..],
        [
            section(&["Title: 1"], "oddPage", false),
            // The first plate takes the page that the introduction starts on.
            section(&["#"], "oddPage", false),
            section(&["#"], "nextPage", false),
            section(&["Introduction."], "nextPage", false),
            section(&["Title: 2", "Chapter."], "oddPage", true),
            section(&["#"], "nextPage", false),
        ]
    );
}

#[test]
fn a_chapter_that_flows_on_starts_a_new_page_after_a_plate() {
    let chapters = || {
        vec![
            vec![prose("One."), picture("wide.png")],
            vec![picture("wide.png"), prose("Two.")],
            vec![prose("Three.")],
        ]
    };
    let same_page = |project: &Project| {
        export(&with_layout(project, |l| {
            l.chapter_start = ChapterStart::SamePage;
            l.chapter_top_space_mm = 40.0;
            l.chapter_break_space_mm = 15.0;
            l.include_title_page = false;
            l.include_end_page = false;
        }))
    };
    let mut project = book(chapters(), plate());
    project.volumes[0].toc.enabled = false;
    let parts = same_page(&project);
    assert_well_formed(&parts);
    assert_eq!(
        outline(&parts),
        [
            section(&["Title: 1", "One."], "oddPage", true),
            section(&["#"], "nextPage", false),
            section(&["Title: 2"], "nextPage", true),
            section(&["#"], "nextPage", false),
            section(&["Two.", "Title: 3", "Three."], "nextPage", false),
        ]
    );
    let document = part(&parts, "word/document.xml");
    let space_above = |title: &str| {
        let p = w_all(document.root_element(), "p")
            .find(|p| words(*p) == title)
            .expect("title");
        let spacing = w_child(w_child(p, "pPr").expect("pPr"), "spacing");
        spacing.and_then(|n| n.attribute((W, "before")).map(str::to_string))
    };
    // The style sets the space of a chapter at the top of a page.
    assert_eq!(space_above("Title: 2"), None);
    assert_eq!(space_above("Title: 3").as_deref(), Some("850"), "15 mm");
}

#[test]
fn a_plate_in_a_quote_leaves_the_words_around_it_quoted() {
    let quote = Block::BlockQuote(vec![
        prose("Said before."),
        picture("wide.png"),
        prose("Figure 1."),
        prose("Said after."),
    ]);
    let project = book(vec![vec![prose("Text."), quote, prose("More.")]], plate());
    let parts = export(&project);
    assert_well_formed(&parts);
    let document = part(&parts, "word/document.xml");
    let found: Vec<Vec<(&str, String)>> = sections(&document)
        .iter()
        .map(|(content, _)| content.iter().map(|p| (style_of(*p), words(*p))).collect())
        .collect();
    let at = found
        .iter()
        .position(|content| content.iter().any(|(id, _)| *id == "QuireFigure"))
        .expect("plate");
    let quoted = |s: &str| ("Quote", s.to_string());
    assert_eq!(found[at - 1].last(), Some(&quoted("Said before.")));
    assert_eq!(found[at][1..], [quoted("Figure 1.")]);
    let after = [quoted("Said after."), ("Normal", "More.".to_string())];
    assert_eq!(found[at + 1], after);
}

/// A drawing: its size before it turns, its turn in degrees, and the crop of the left, top, right
/// and bottom of the picture.
type Shot = ((f64, f64), u32, [f64; 4]);

/// The only element with this name under `root`.
fn one<'a>(root: Node<'a, 'a>, ns: &str, tag: &str) -> Option<Node<'a, 'a>> {
    let mut found = root.descendants().filter(|n| n.has_tag_name((ns, tag)));
    let first = found.next();
    assert!(found.next().is_none(), "one {tag}");
    first
}

fn number(n: Node<'_, '_>, name: &str) -> f64 {
    n.attribute(name)
        .map_or(0.0, |v| v.parse().expect("number"))
}

fn size_of(n: Node<'_, '_>) -> (f64, f64) {
    (number(n, "cx"), number(n, "cy"))
}

fn shot(inline: Node<'_, '_>) -> Shot {
    let picture = one(inline, PIC, "pic").expect("picture");
    let frame = one(picture, A, "xfrm").expect("xfrm");
    let crop = one(picture, A, "srcRect").map_or([0.0; 4], |rect| {
        ["l", "t", "r", "b"].map(|side| number(rect, side) / 100_000.0)
    });
    let turn = (number(frame, "rot") / 60_000.0) as u32;
    (size_of(one(frame, A, "ext").expect("ext")), turn, crop)
}

/// The only drawing of the file, which takes up as much of its line as it does of the page.
fn drawing_of(parts: &Parts) -> Shot {
    let document = part(parts, "word/document.xml");
    let inlines: Vec<_> = document
        .descendants()
        .filter(|n| n.has_tag_name((WP, "inline")))
        .collect();
    let first = shot(inlines[0]);
    let (size, turn, _) = first;
    let extent = size_of(one(inlines[0], WP, "extent").expect("extent"));
    if turn.is_multiple_of(180) {
        assert_eq!(inlines.len(), 1);
        assert_eq!(extent, size);
        return first;
    }

    assert_eq!(extent, (size.1, size.0), "the size on its side");
    let group = one(inlines[0], WPG, "wgp").expect("group");
    let group_frame = one(group, WPG, "grpSpPr").expect("grpSpPr");
    for tag in ["ext", "chExt"] {
        assert_eq!(size_of(one(group_frame, A, tag).expect(tag)), extent);
    }
    let place = one(one(group, PIC, "pic").expect("picture"), A, "off").expect("off");
    let middle = |at: &str, length: f64| number(place, at) + length / 2.0;
    assert!((middle("x", size.0) - extent.0 / 2.0).abs() <= 1.0);
    assert!((middle("y", size.1) - extent.1 / 2.0).abs() <= 1.0);

    // Readers without groups get the same picture alone, with the room it needs around its line.
    let [_, alone] = inlines[..] else {
        panic!("two forms");
    };
    assert_eq!(shot(alone), first);
    let overhang = one(alone, WP, "effectExtent").expect("effectExtent");
    let beside = number(overhang, "l") + number(overhang, "r");
    let above = number(overhang, "t") + number(overhang, "b");
    let longest = size.0.max(size.1);
    assert!((size.0 + beside - longest).abs() <= 1.0);
    assert!((size.1 + above - longest).abs() <= 1.0);
    first
}

#[test]
fn a_plate_is_framed_turned_and_cropped_as_print_does_it() {
    use ImageRotation::{Deg0, Deg90, Deg180, Deg270};
    for (plate_fit, zoom) in [
        (PageArtworkFit::Margins, 1.0),
        (PageArtworkFit::Contain, 1.0),
        (PageArtworkFit::Cover, 1.0),
        (PageArtworkFit::Margins, 3.0),
        (PageArtworkFit::Cover, 2.0),
    ] {
        // The index of the edge of the picture that lies at the right of the page.
        for (rotation, right_edge) in [(Deg0, 2), (Deg90, 1), (Deg180, 0), (Deg270, 3)] {
            let context = format!("{plate_fit:?} {zoom} {rotation:?}");
            let spec = ImageSpec {
                plate_fit,
                rotation,
                zoom,
                offset_x: 1.0,
                ..plate()
            };
            let project = book(vec![vec![picture("wide.png")]], spec);
            let layout = &project.volumes[0].layout;
            let (body_w, body_h) = (
                crate::images::body_width_mm(layout),
                crate::images::body_height_mm(layout),
            );
            let (trim_w, trim_h) = (layout.trim_width_mm, layout.trim_height_mm);
            let parts = export(&project);
            assert_well_formed(&parts);
            let ((width, height), turn, crop) = drawing_of(&parts);
            assert_eq!(turn, u32::from(rotation.degrees()), "{context}");

            // Nothing is stretched: the picture is twice as wide as high.
            let [left, top, right, bottom] = crop;
            let shown = 2.0 * (1.0 - left - right) / (1.0 - top - bottom);
            assert!((width / height / shown - 1.0).abs() < 1e-3, "{context}");

            let mm = |emu: f64| emu / 36_000.0;
            let (on_page_w, on_page_h) = rotation.rotated_dims_f64(mm(width), mm(height));
            let (room_w, room_h) = match plate_fit {
                PageArtworkFit::Margins => (body_w, body_h),
                _ => (trim_w, trim_h),
            };
            assert!(
                on_page_w <= room_w + 0.01 && on_page_h <= room_h,
                "{context}"
            );
            if plate_fit == PageArtworkFit::Cover {
                assert!((on_page_w - trim_w).abs() < 0.01, "{context}");
                assert!(on_page_h > trim_h - 2.0, "{context}");
            }

            // The focus is at the right of the page, so that side loses nothing.
            assert_eq!(crop[right_edge], 0.0, "{context}");
            let is_cut = zoom > 1.0 || plate_fit == PageArtworkFit::Cover;
            assert_eq!(crop.iter().any(|share| *share > 0.0), is_cut, "{context}");
        }
    }
}

/// A picture that reaches the edges of the paper needs a page without margins, and its caption
/// still stands under the text.
#[test]
fn only_a_plate_that_bleeds_has_a_page_without_margins() {
    for (plate_fit, bleeds) in [
        (PageArtworkFit::Margins, false),
        (PageArtworkFit::Contain, true),
        (PageArtworkFit::Cover, true),
    ] {
        let spec = ImageSpec {
            plate_fit,
            caption_override: Some("The coast".into()),
            ..plate()
        };
        let project = book(vec![vec![picture("wide.png"), prose("Text.")]], spec);
        let project = with_layout(&project, |l| {
            l.margin_inner_mm = 22.0;
            l.margin_outer_mm = 12.0;
        });
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        let page_margins = |section: Node<'_, '_>| {
            let margins = w_child(section, "pgMar").expect("pgMar");
            ["top", "right", "bottom", "left"].map(|side| {
                let value = margins.attribute((W, side)).expect("margin");
                value.parse::<i64>().expect("number")
            })
        };
        let [top, right, bottom, left] = page_margins(plate_page(&document));
        let text = page_margins(section_with(&document, "Text."));
        assert_eq!(right + left, text[1] + text[3], "a line keeps its length");
        assert_eq!((top, bottom) == (0, 0), bleeds);
        let is_even = (left - right).abs() <= 1;
        assert_eq!(is_even, bleeds, "the same on left and right pages");

        let figure = w_all(document.root_element(), "p")
            .find(|p| style_of(*p) == "QuireFigure")
            .expect("figure");
        let indent = w_child(w_child(figure, "pPr").expect("pPr"), "ind").expect("ind");
        let ends = ["left", "right"].map(|end| {
            let value = indent.attribute((W, end)).expect("indent");
            value.parse::<i64>().expect("number")
        });
        assert_eq!(ends, if bleeds { [-left, -right] } else { [0, 0] });
        let caption = w_all(document.root_element(), "p").find(|p| words(*p) == "The coast");
        assert_eq!(caption.map(style_of), Some("Caption"));
    }
}

/// Print has no page for a picture it cannot load, and the file keeps it in the text.
#[test]
fn a_picture_that_does_not_load_gets_no_page_of_its_own() {
    let blocks = vec![prose("Before."), picture("wide.png"), prose("After.")];
    let mut project = book(vec![blocks], plate());
    let work = project.work_mut().expect("literary");
    work.assets
        .insert("wide.png", "image/png", b"not a picture".to_vec());
    let shown = outline(&export(&project));
    let expected = ["Title: 1", "Before.", "#", "After."];
    assert!(
        shown.iter().any(|(words, ..)| words[..] == expected),
        "{shown:?}"
    );
}

#[test]
fn an_image_that_stays_with_the_next_paragraph_takes_its_caption_along() {
    let kept = |placement, caption: Option<&str>, marks: &[usize]| -> Vec<(String, bool)> {
        let spec = ImageSpec {
            placement,
            caption_override: caption.map(str::to_string),
            ..ImageSpec::default()
        };
        let blocks = vec![
            prose("Before."),
            picture("wide.png"),
            prose("Figure 1."),
            prose("After."),
        ];
        let project = with_layout(&book(vec![blocks], spec), |l| {
            let marks = marks.iter().copied().collect();
            l.keep_with_next_blocks = [(NodeId(1), marks)].into();
        });
        let parts = export(&project);
        let document = part(&parts, "word/document.xml");
        w_all(document.root_element(), "p")
            .filter(|p| !is_generated(style_of(*p)))
            .skip(1)
            .map(|p| {
                let p_pr = w_child(p, "pPr").expect("pPr");
                (words(p), w_child(p_pr, "keepNext").is_some())
            })
            .collect()
    };
    let expected = |caption: &str, caption_is_kept: bool| {
        [
            ("Before.", false),
            // The picture always stays with its caption.
            ("", true),
            (caption, caption_is_kept),
            ("After.", false),
        ]
        .map(|(words, is_kept)| (words.to_string(), is_kept))
    };
    use ImagePlacement::{FullPagePlate, Inline};
    for caption in [None, Some("Figure one")] {
        let shown = caption.unwrap_or("Figure 1.");
        // A mark on the caption belongs to the picture above it too.
        for marks in [&[1][..], &[2], &[1, 2]] {
            assert_eq!(
                kept(Inline, caption, marks),
                expected(shown, true),
                "{marks:?}"
            );
            // A plate is alone on its page.
            assert_eq!(kept(FullPagePlate, caption, marks), expected(shown, false));
        }
        assert_eq!(kept(Inline, caption, &[]), expected(shown, false));
    }
}
